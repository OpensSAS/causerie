//! OAuth 2.1 pour le serveur MCP : un assistant IA (Claude…) agit au nom d'un utilisateur,
//! qui l'autorise depuis Causerie (lecture seule, ou lecture et écriture) et peut le révoquer.
//!
//! - Métadonnées : RFC 8414 (serveur d'autorisation) et RFC 9728 (ressource protégée).
//! - Enregistrement dynamique des clients : RFC 7591.
//! - Code d'autorisation avec PKCE (S256) obligatoire ; jetons de renouvellement à usage unique.
//! - L'écran d'autorisation est une page de l'application (connexion, SSO compris).

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Form, Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{ok, parse, sso::base_url};
use crate::{
    auth::{new_token, AuthUser},
    error::AppResult,
    fail,
    model::get_user,
    state::{now_ms, AppState},
};

const CODE_TTL_MS: i64 = 5 * 60 * 1000;
const ACCESS_TTL_MS: i64 = 60 * 60 * 1000;
const REFRESH_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// `admin` : réglages du serveur (modèles d'emails), proposé aux seuls administrateurs.
pub const SCOPES: [&str; 3] = ["read", "write", "admin"];

fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Erreur au format OAuth (RFC 6749 § 5.2).
fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(json!({ "error": error, "error_description": description }))).into_response()
}

/* Métadonnées ------------------------------------------------------------------ */

/// GET /.well-known/oauth-authorization-server
pub async fn server_metadata(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let base = base_url(&state, &headers)?;
    Ok(Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": SCOPES,
    })))
}

/// GET /.well-known/oauth-protected-resource[/mcp]
pub async fn resource_metadata(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Json<Value>> {
    let base = base_url(&state, &headers)?;
    Ok(Json(json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "scopes_supported": SCOPES,
        "bearer_methods_supported": ["header"],
        "resource_name": "Causerie",
    })))
}

/* Enregistrement dynamique --------------------------------------------------------- */

/// Adresse de retour acceptable : https, ou http sur la machine elle-même (applications de bureau),
/// ou un schéma propre à une application. Jamais javascript:, data:, file:…
fn redirect_ok(uri: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(uri) else { return false };
    if url.fragment().is_some() || uri.len() > 500 {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        "javascript" | "data" | "file" | "vbscript" | "blob" | "about" | "ws" | "wss" | "ftp" => false,
        _ => true,
    }
}

/// Correspondance d'une adresse de retour : exacte, sauf le port pour les adresses locales (RFC 8252).
fn redirect_matches(registered: &str, given: &str) -> bool {
    if registered == given {
        return true;
    }
    let (Ok(a), Ok(b)) = (reqwest::Url::parse(registered), reqwest::Url::parse(given)) else { return false };
    let local = |u: &reqwest::Url| u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    local(&a) && local(&b) && a.host_str() == b.host_str() && a.path() == b.path() && a.query() == b.query()
}

#[derive(Deserialize)]
pub struct Registration {
    #[serde(default)]
    redirect_uris: Vec<String>,
    #[serde(default)]
    client_name: Option<String>,
}

/// POST /oauth/register
pub async fn register(State(state): State<AppState>, crate::limits::ClientIp(ip): crate::limits::ClientIp, body: Bytes) -> Response {
    if state.limits.take(&format!("oauthreg:ip:{ip}"), 20, crate::limits::HOUR).is_err() {
        return oauth_error(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Trop d'enregistrements : réessayez plus tard");
    }
    let Ok(input) = serde_json::from_slice::<Registration>(&body) else {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "JSON invalide");
    };
    if input.redirect_uris.is_empty() || input.redirect_uris.len() > 10 || !input.redirect_uris.iter().all(|u| redirect_ok(u)) {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "Adresses de retour invalides");
    }
    let name: String = input.client_name.unwrap_or_else(|| "Application MCP".into()).trim().chars().take(200).collect();
    let client_id = new_token();
    let saved = sqlx::query("INSERT INTO oauth_clients (client_id, client_name, redirect_uris, created_at) VALUES (?, ?, ?, ?)")
        .bind(&client_id)
        .bind(&name)
        .bind(json!(input.redirect_uris).to_string())
        .bind(now_ms())
        .execute(&state.db)
        .await;
    if saved.is_err() {
        return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Enregistrement impossible");
    }
    (
        StatusCode::CREATED,
        Json(json!({
            "client_id": client_id,
            "client_name": name,
            "redirect_uris": input.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "client_id_issued_at": now_ms() / 1000,
        })),
    )
        .into_response()
}

async fn client(state: &AppState, client_id: &str) -> AppResult<Option<(String, Vec<String>)>> {
    let row: Option<(String, String)> = sqlx::query_as("SELECT client_name, redirect_uris FROM oauth_clients WHERE client_id = ?")
        .bind(client_id)
        .fetch_optional(&state.db)
        .await?;
    Ok(row.map(|(name, uris)| (name, serde_json::from_str(&uris).unwrap_or_default())))
}

/* Autorisation (page de l'application) ------------------------------------------- */

#[derive(Deserialize)]
pub struct AuthorizeParams {
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    resource: Option<String>,
    /// Réponse de l'utilisateur : « read » ou « read write ».
    #[serde(default)]
    granted: Option<String>,
}

/// GET /oauth/authorize : la page d'autorisation est celle de l'application, à la racine
/// (ses fichiers sont référencés en relatif, pour l'application Tauri).
pub async fn authorize_page(uri: axum::http::Uri) -> axum::response::Redirect {
    let query = uri.query().unwrap_or("");
    axum::response::Redirect::to(&format!("/?oauth_authorize=1&{query}"))
}

/// Vérifie la demande ; une adresse de retour inconnue n'est jamais utilisée pour rediriger.
async fn check_request(state: &AppState, p: &AuthorizeParams) -> AppResult<String> {
    let Some((name, uris)) = client(state, &p.client_id).await? else { fail!(bad_request, "Application inconnue : reconnectez-la depuis l'assistant.") };
    if !uris.iter().any(|u| redirect_matches(u, &p.redirect_uri)) {
        fail!(bad_request, "Adresse de retour non enregistrée pour cette application.");
    }
    if p.response_type != "code" {
        fail!(bad_request, "Type de réponse non pris en charge.");
    }
    if p.code_challenge_method != "S256" || p.code_challenge.len() < 43 || p.code_challenge.len() > 128 {
        fail!(bad_request, "PKCE (S256) obligatoire.");
    }
    Ok(name)
}

fn requested_scopes(scope: Option<&str>, admin: bool) -> Vec<&'static str> {
    let asked: Vec<&str> = scope.unwrap_or("read write").split_whitespace().collect();
    let list: Vec<&'static str> =
        SCOPES.iter().copied().filter(|s| (asked.is_empty() || asked.contains(s)) && (*s != "admin" || admin)).collect();
    if list.is_empty() { vec!["read"] } else { list }
}

/// GET /api/oauth/request : ce que la page d'autorisation doit afficher.
pub async fn request_info(State(state): State<AppState>, user: AuthUser, Query(p): Query<AuthorizeParams>) -> AppResult<Json<Value>> {
    let name = check_request(&state, &p).await?;
    Ok(Json(json!({ "clientName": name, "scopes": requested_scopes(p.scope.as_deref(), user.is_admin()), "redirectHost": reqwest::Url::parse(&p.redirect_uri).ok().and_then(|u| u.host_str().map(str::to_string)) })))
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> String {
    let mut url = reqwest::Url::parse(base).expect("adresse vérifiée");
    url.query_pairs_mut().extend_pairs(pairs);
    url.to_string()
}

/// POST /api/oauth/decide : l'utilisateur accepte (granted = scopes) ou refuse (granted absent).
pub async fn decide(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let p: AuthorizeParams = parse(&body)?;
    check_request(&state, &p).await?;
    let st = p.state.clone().unwrap_or_default();
    let mut extra: Vec<(&str, &str)> = Vec::new();
    if !st.is_empty() {
        extra.push(("state", &st));
    }
    let Some(granted) = p.granted.as_deref() else {
        let mut pairs = vec![("error", "access_denied")];
        pairs.extend(extra);
        return Ok(Json(json!({ "redirect": with_query(&p.redirect_uri, &pairs) })));
    };
    let allowed = requested_scopes(p.scope.as_deref(), user.is_admin());
    let mut scopes: Vec<&str> = granted.split_whitespace().filter(|s| allowed.contains(s)).collect();
    if !scopes.contains(&"read") {
        scopes.insert(0, "read"); // écrire sans lire n'a pas de sens
    }
    let scope = scopes.join(" ");
    let code = new_token();
    sqlx::query("DELETE FROM oauth_codes WHERE created_at < ?").bind(now_ms() - CODE_TTL_MS).execute(&state.db).await?;
    sqlx::query(
        "INSERT INTO oauth_codes (code_hash, client_id, user_id, redirect_uri, code_challenge, scope, resource, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(hash(&code))
    .bind(&p.client_id)
    .bind(user.id)
    .bind(&p.redirect_uri)
    .bind(&p.code_challenge)
    .bind(&scope)
    .bind(p.resource.clone().unwrap_or_default().chars().take(500).collect::<String>())
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    let mut pairs = vec![("code", code.as_str())];
    pairs.extend(extra);
    Ok(Json(json!({ "redirect": with_query(&p.redirect_uri, &pairs) })))
}

/* Jetons ------------------------------------------------------------------------- */

#[derive(Deserialize)]
pub struct TokenRequest {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
}

async fn issue(state: &AppState, client_id: &str, user_id: i64, scope: &str, resource: &str) -> AppResult<Value> {
    let (access, refresh) = (new_token(), new_token());
    let now = now_ms();
    for (token, kind, ttl) in [(&access, "access", ACCESS_TTL_MS), (&refresh, "refresh", REFRESH_TTL_MS)] {
        sqlx::query(
            "INSERT INTO oauth_tokens (token_hash, kind, client_id, user_id, scope, resource, expires_at, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(hash(token))
        .bind(kind)
        .bind(client_id)
        .bind(user_id)
        .bind(scope)
        .bind(resource)
        .bind(now + ttl)
        .bind(now)
        .execute(&state.db)
        .await?;
    }
    sqlx::query("DELETE FROM oauth_tokens WHERE expires_at < ?").bind(now).execute(&state.db).await?;
    Ok(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": ACCESS_TTL_MS / 1000,
        "refresh_token": refresh,
        "scope": scope,
    }))
}

/// POST /oauth/token (formulaire)
pub async fn token(State(state): State<AppState>, Form(t): Form<TokenRequest>) -> Response {
    match token_inner(&state, t).await {
        Ok(Ok(v)) => ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response(),
        Ok(Err((error, description))) => oauth_error(StatusCode::BAD_REQUEST, error, description),
        Err(e) => oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", &e.message),
    }
}

type Grant = Result<Value, (&'static str, &'static str)>;

async fn token_inner(state: &AppState, t: TokenRequest) -> AppResult<Grant> {
    let client_id = t.client_id.unwrap_or_default();
    match t.grant_type.as_str() {
        "authorization_code" => {
            let code = t.code.unwrap_or_default();
            let row: Option<(String, i64, String, String, String, String, i64)> = sqlx::query_as(
                "SELECT CAST(client_id AS CHAR), user_id, redirect_uri, code_challenge, scope, resource, created_at FROM oauth_codes WHERE code_hash = ?",
            )
            .bind(hash(&code))
            .fetch_optional(&state.db)
            .await?;
            // Usage unique, même en cas d'échec.
            sqlx::query("DELETE FROM oauth_codes WHERE code_hash = ?").bind(hash(&code)).execute(&state.db).await?;
            let Some((cid, user_id, redirect, challenge, scope, resource, created)) = row else {
                return Ok(Err(("invalid_grant", "Code inconnu ou déjà utilisé")));
            };
            if created < now_ms() - CODE_TTL_MS {
                return Ok(Err(("invalid_grant", "Code expiré")));
            }
            if cid != client_id || t.redirect_uri.as_deref() != Some(redirect.as_str()) {
                return Ok(Err(("invalid_grant", "Client ou adresse de retour différents")));
            }
            let verifier = t.code_verifier.unwrap_or_default();
            if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != challenge {
                return Ok(Err(("invalid_grant", "Vérification PKCE échouée")));
            }
            if !user_active(state, user_id).await? {
                return Ok(Err(("invalid_grant", "Compte désactivé")));
            }
            Ok(Ok(issue(state, &cid, user_id, &scope, &resource).await?))
        }
        "refresh_token" => {
            let refresh = t.refresh_token.unwrap_or_default();
            let row: Option<(String, i64, String, String, i64)> = sqlx::query_as(
                "SELECT CAST(client_id AS CHAR), user_id, scope, resource, expires_at FROM oauth_tokens WHERE token_hash = ? AND kind = 'refresh'",
            )
            .bind(hash(&refresh))
            .fetch_optional(&state.db)
            .await?;
            sqlx::query("DELETE FROM oauth_tokens WHERE token_hash = ?").bind(hash(&refresh)).execute(&state.db).await?;
            let Some((cid, user_id, scope, resource, expires)) = row else {
                return Ok(Err(("invalid_grant", "Jeton de renouvellement inconnu ou révoqué")));
            };
            if expires < now_ms() || (!client_id.is_empty() && cid != client_id) {
                return Ok(Err(("invalid_grant", "Jeton de renouvellement expiré")));
            }
            if !user_active(state, user_id).await? {
                return Ok(Err(("invalid_grant", "Compte désactivé")));
            }
            Ok(Ok(issue(state, &cid, user_id, &scope, &resource).await?))
        }
        _ => Ok(Err(("unsupported_grant_type", "Type d'autorisation non pris en charge"))),
    }
}

async fn user_active(state: &AppState, user_id: i64) -> AppResult<bool> {
    Ok(get_user(state, user_id).await?.is_some_and(|u| !u.disabled))
}

#[derive(Deserialize)]
pub struct Revoke {
    token: String,
}

/// POST /oauth/revoke (RFC 7009) : toujours 200.
pub async fn revoke(State(state): State<AppState>, Form(r): Form<Revoke>) -> Response {
    let _ = sqlx::query("DELETE FROM oauth_tokens WHERE token_hash = ?").bind(hash(&r.token)).execute(&state.db).await;
    StatusCode::OK.into_response()
}

/// Jeton d'accès valide -> (utilisateur, scopes).
pub async fn bearer(state: &AppState, headers: &HeaderMap) -> AppResult<Option<(AuthUser, Vec<String>)>> {
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
    else {
        return Ok(None);
    };
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT user_id, scope FROM oauth_tokens WHERE token_hash = ? AND kind = 'access' AND expires_at > ?")
            .bind(hash(token.trim()))
            .bind(now_ms())
            .fetch_optional(&state.db)
            .await?;
    let Some((user_id, scope)) = row else { return Ok(None) };
    let Some(u) = get_user(state, user_id).await?.filter(|u| !u.disabled) else { return Ok(None) };
    let user = AuthUser { id: u.id, username: u.username, display_name: u.display_name, role: u.role, token: String::new() };
    Ok(Some((user, scope.split_whitespace().map(str::to_string).collect())))
}

/* Applications autorisées (profil) ------------------------------------------------- */

/// GET /api/oauth/grants : assistants autorisés par l'utilisateur.
pub async fn grants(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let rows: Vec<(String, String, String, i64, i64)> = sqlx::query_as(
        "SELECT CAST(c.client_id AS CHAR), c.client_name, MAX(t.scope), MIN(t.created_at), MAX(t.created_at)
         FROM oauth_tokens t JOIN oauth_clients c ON c.client_id = t.client_id
         WHERE t.user_id = ? AND t.kind = 'refresh' AND t.expires_at > ?
         GROUP BY c.client_id, c.client_name ORDER BY MAX(t.created_at) DESC",
    )
    .bind(user.id)
    .bind(now_ms())
    .fetch_all(&state.db)
    .await?;
    let list: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, scope, first, last)| json!({ "clientId": id, "name": name, "scope": scope, "since": first, "lastUsed": last }))
        .collect();
    Ok(Json(json!({ "grants": list })))
}

/// DELETE /api/oauth/grants/{client_id} : révoque tous les jetons de cet assistant pour l'utilisateur.
pub async fn revoke_grant(State(state): State<AppState>, user: AuthUser, Path(client_id): Path<String>) -> AppResult<Json<Value>> {
    sqlx::query("DELETE FROM oauth_tokens WHERE user_id = ? AND client_id = ?").bind(user.id).bind(&client_id).execute(&state.db).await?;
    sqlx::query("DELETE FROM oauth_codes WHERE user_id = ? AND client_id = ?").bind(user.id).bind(&client_id).execute(&state.db).await?;
    Ok(ok())
}

/// Erreur 401 avec l'indication de l'endroit où s'autoriser (RFC 9728 § 5.1).
pub fn unauthorized(state: &AppState, headers: &HeaderMap) -> Response {
    let base = base_url(state, headers).unwrap_or_default();
    let challenge = format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\"");
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, challenge)], Json(json!({ "error": "invalid_token" }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresses_de_retour() {
        assert!(redirect_ok("https://claude.ai/api/mcp/auth_callback"));
        assert!(redirect_ok("http://localhost:6274/oauth/callback"));
        assert!(redirect_ok("cursor://anysphere.cursor-retrieval/oauth/callback"));
        assert!(!redirect_ok("http://exemple.fr/callback"));
        assert!(!redirect_ok("javascript:alert(1)"));
        assert!(!redirect_ok("https://a.fr/cb#frag"));
        assert!(redirect_matches("http://127.0.0.1:3000/cb", "http://127.0.0.1:51234/cb"));
        assert!(!redirect_matches("https://a.fr/cb", "https://a.fr/cb2"));
    }
}
