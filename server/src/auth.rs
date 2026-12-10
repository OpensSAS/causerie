use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, Method},
    middleware::Next,
    response::Response,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;

use crate::{
    error::{AppError, AppResult},
    state::{now_ms, AppState},
};

pub const COOKIE: &str = "causerie_session";

/// Utilisateur authentifié (session valide).
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub token: String,
}

impl AuthUser {
    /// Compte invité : ne voit que ses canaux, ne parcourt pas l'annuaire, ne crée rien.
    pub fn is_guest(&self) -> bool {
        self.role == "guest"
    }

    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

/// Le hachage des mots de passe est volontairement coûteux : au plus 4 à la fois,
/// pour qu'une rafale de connexions ne sature pas le processeur.
static HASHING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

pub async fn hash_password(password: String) -> AppResult<String> {
    let _permit = HASHING.acquire().await;
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(AppError::internal)
    })
    .await
    .map_err(AppError::internal)?
}

/// Empreinte venue de Rocket.Chat (bcrypt), à convertir en Argon2 à la connexion.
pub fn is_legacy_hash(hash: &str) -> bool {
    hash.starts_with("$2")
}

pub async fn verify_password(password: String, hash: String) -> bool {
    let _permit = HASHING.acquire().await;
    tokio::task::spawn_blocking(move || {
        if is_legacy_hash(&hash) {
            use sha2::{Digest, Sha256};
            let digest = hex::encode(Sha256::digest(password.as_bytes()));
            return bcrypt::verify(digest, &hash).unwrap_or(false);
        }
        PasswordHash::new(&hash)
            .map(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

/// Hachage factice utilisé quand le compte n'existe pas, pour que le temps de réponse
/// ne révèle pas si un identifiant existe.
pub static DUMMY_HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(b"factice", &salt).unwrap().to_string()
});

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Les sessions sont gardées en base sous forme d'empreinte (SHA-256) : lire la base
/// ou une sauvegarde ne donne pas de jeton utilisable.
pub fn session_key(token: &str) -> String {
    sha256_hex(token)
}

pub async fn create_session(state: &AppState, user_id: i64) -> AppResult<String> {
    let token = new_token();
    let now = now_ms();
    sqlx::query("INSERT INTO sessions (token, user_id, created_at, last_seen) VALUES (?, ?, ?, ?)")
        .bind(session_key(&token))
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&state.db)
        .await?;
    Ok(token)
}

pub fn session_cookie(state: &AppState, token: &str) -> String {
    let max_age = state.config.session_days * 86400;
    let secure = if state.config.secure_cookies { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")
}

pub fn clear_cookie() -> String {
    format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
}

pub fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == COOKIE && !v.is_empty()).then(|| v.to_string())
    })
}

pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ").map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    last_seen: i64,
    id: i64,
    username: String,
    display_name: String,
    role: String,
    disabled: bool,
    expires_at: Option<i64>,
}

/// Préfixe des jetons d'API des bots (les jetons de session n'en ont pas).
pub const BOT_TOKEN_PREFIX: &str = "cbot_";

pub fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Jeton d'API d'un bot : stocké sous forme d'empreinte, sans expiration.
async fn bot_from_token(state: &AppState, token: &str) -> AppResult<Option<AuthUser>> {
    if token.len() > 80 {
        return Ok(None);
    }
    let hash = sha256_hex(token);
    let row: Option<(Option<i64>, i64, String, String, String, bool, bool)> = sqlx::query_as(
        "SELECT t.last_used, u.id, u.username, u.display_name, u.role, u.disabled, u.bot
         FROM bot_tokens t JOIN users u ON u.id = t.user_id WHERE t.token_hash = ?",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await?;
    let Some((last_used, id, username, display_name, role, disabled, bot)) = row else { return Ok(None) };
    if disabled || !bot {
        return Ok(None);
    }
    let now = now_ms();
    if last_used.is_none_or(|l| now - l > 3_600_000) {
        sqlx::query("UPDATE bot_tokens SET last_used = ? WHERE token_hash = ?").bind(now).bind(&hash).execute(&state.db).await?;
    }
    Ok(Some(AuthUser { id, username, display_name, role, token: token.to_string() }))
}

/// Retrouve l'utilisateur d'un jeton de session ; supprime les sessions expirées.
pub async fn user_from_token(state: &AppState, token: &str) -> AppResult<Option<AuthUser>> {
    if token.starts_with(BOT_TOKEN_PREFIX) {
        return bot_from_token(state, token).await;
    }
    if token.len() > 64 {
        return Ok(None);
    }
    // À partir d'ici, « token » est l'empreinte gardée en base (jamais le jeton lui-même).
    let key = session_key(token);
    let token = key.as_str();
    let row: Option<SessionRow> = sqlx::query_as(
        "SELECT s.last_seen, u.id, u.username, u.display_name, u.role, u.disabled, u.expires_at
         FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token = ?",
    )
    .bind(token)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else { return Ok(None) };

    let now = now_ms();
    let max_age = state.config.session_days * 86_400_000;
    let expired = row.expires_at.is_some_and(|e| e <= now);
    if row.disabled || expired || now - row.last_seen > max_age {
        sqlx::query("DELETE FROM sessions WHERE token = ?").bind(token).execute(&state.db).await?;
        return Ok(None);
    }
    // Rafraîchit la session au plus une fois par heure.
    if now - row.last_seen > 3_600_000 {
        sqlx::query("UPDATE sessions SET last_seen = ? WHERE token = ?")
            .bind(now)
            .bind(token)
            .execute(&state.db)
            .await?;
    }
    Ok(Some(AuthUser {
        id: row.id,
        username: row.username,
        display_name: row.display_name,
        role: row.role,
        token: token.to_string(),
    }))
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token = bearer_token(&parts.headers).or_else(|| cookie_token(&parts.headers));
        let Some(token) = token else {
            return Err(AppError::unauthorized("Non connecté"));
        };
        user_from_token(state, &token)
            .await?
            .ok_or_else(|| AppError::unauthorized("Non connecté"))
    }
}

/// La session (ou le jeton de bot) d'une connexion temps réel ouverte vaut-elle toujours ?
/// En cas d'erreur de base passagère, on ne coupe pas.
pub async fn still_valid(state: &AppState, user: &AuthUser) -> bool {
    let found: Result<i64, _> = if user.token.starts_with(BOT_TOKEN_PREFIX) {
        sqlx::query_scalar("SELECT COUNT(*) FROM bot_tokens t JOIN users u ON u.id = t.user_id WHERE t.token_hash = ? AND NOT u.disabled")
            .bind(sha256_hex(&user.token))
            .fetch_one(&state.db)
            .await
    } else {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token = ? AND NOT u.disabled AND (u.expires_at IS NULL OR u.expires_at > ?)",
        )
        .bind(&user.token)
        .bind(now_ms())
        .fetch_one(&state.db)
        .await
    };
    found.map(|n| n > 0).unwrap_or(true)
}

/// Événement de sécurité (mot de passe changé, compte désactivé…) : tout ce qui donne accès
/// au compte est retiré. `keep` : la session en cours, quand la personne agit elle-même.
pub async fn revoke_access(state: &AppState, user_id: i64, keep: Option<&str>) -> AppResult<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token <> ?").bind(user_id).bind(keep.unwrap_or("")).execute(&state.db).await?;
    // Assistants IA (MCP) : ils devront être autorisés de nouveau.
    sqlx::query("DELETE FROM oauth_tokens WHERE user_id = ?").bind(user_id).execute(&state.db).await?;
    sqlx::query("DELETE FROM oauth_codes WHERE user_id = ?").bind(user_id).execute(&state.db).await?;
    state.hub.disconnect_user_except(user_id, keep).await;
    Ok(())
}

/// Administrateur authentifié.
#[allow(dead_code)]
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if !user.is_admin() {
            return Err(AppError::forbidden("Réservé aux administrateurs"));
        }
        Ok(AdminUser(user))
    }
}

/// Hôte du site tel que vu par le client (derrière un proxy : X-Forwarded-Host).
pub fn request_host(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or("").trim().to_string())
}

/// L'origine est-elle le site lui-même ou une origine autorisée (applications Tauri) ?
pub fn origin_allowed(state: &AppState, headers: &HeaderMap, origin: &str) -> bool {
    let origin = origin.trim_end_matches('/');
    if state.config.allowed_origins.iter().any(|o| o == origin) {
        return true;
    }
    let origin_host = origin.split_once("://").map(|(_, h)| h).unwrap_or("");
    request_host(headers).is_some_and(|h| h == origin_host)
}

/// Protection CSRF : toute requête de modification doit venir du site lui-même
/// ou d'une application autorisée. (Le cookie est de plus SameSite=Strict.)
pub async fn check_origin(State(state): State<AppState>, req: Request, next: Next) -> Result<Response, AppError> {
    if !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            if !origin_allowed(&state, req.headers(), origin) {
                return Err(AppError::forbidden("Origine refusée"));
            }
        }
    }
    Ok(next.run(req).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rocket.Chat : bcrypt appliqué à l'empreinte SHA-256 (hexadécimale) du mot de passe.
    #[tokio::test]
    async fn mot_de_passe_rocketchat() {
        use sha2::{Digest, Sha256};
        let digest = hex::encode(Sha256::digest(b"rc-motdepasse-1"));
        let hash = bcrypt::hash(digest, 4).unwrap();
        if std::env::var("AFFICHER_EMPREINTE").is_ok() {
            println!("EMPREINTE {hash}");
        }
        assert!(is_legacy_hash(&hash));
        assert!(verify_password("rc-motdepasse-1".into(), hash.clone()).await);
        assert!(!verify_password("autre".into(), hash).await);
    }
}
