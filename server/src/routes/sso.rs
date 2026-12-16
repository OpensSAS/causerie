//! Connexion unique (SSO) par OpenID Connect : Microsoft 365, Google Workspace, Keycloak, Authentik…
//!
//! Parcours (« authorization code » avec PKCE) :
//! 1. `GET /api/auth/sso/start` : la page part chez le fournisseur ;
//! 2. le fournisseur renvoie sur `GET /api/auth/sso/callback` : le serveur échange le code
//!    contre le jeton d'identité (directement, en HTTPS), trouve ou crée le compte ;
//! 3. retour sur la page avec un code à usage unique (`?sso=…`), échangé par
//!    `POST /api/auth/sso/exchange` contre une session (cookie, ou jeton pour l'application).
//!
//! Le jeton d'identité est reçu directement du fournisseur, par le serveur : sa provenance est
//! garantie par TLS (OpenID Connect Core, § 3.1.3.7) ; émetteur, audience, expiration et nonce
//! sont vérifiés.

use std::{
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::Bytes,
    extract::{Query, State},
    Json,
    http::{header, HeaderMap},
    response::{IntoResponse, Redirect, Response},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    account::{create_sso_user, sso_session},
    ok, parse, trimmed,
};
use crate::{
    auth::{new_token, origin_allowed, request_host, AdminUser},
    config::{parse_domains, OidcConfig},
    error::{AppError, AppResult},
    fail,
    model::get_user,
    state::{now_ms, AppState},
};

const LOGIN_TTL_MS: i64 = 10 * 60 * 1000;
const CODE_TTL_MS: i64 = 2 * 60 * 1000;

pub(super) static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("Causerie-SSO/1.0")
        .build()
        .expect("client HTTP")
});

/// Configuration publiée par le fournisseur (/.well-known/openid-configuration), gardée une heure
/// pour un émetteur donné.
static DISCOVERY: LazyLock<Mutex<Option<(String, Instant, Value)>>> = LazyLock::new(|| Mutex::new(None));

/// Lit la configuration publiée par un fournisseur (sans cache).
async fn fetch_discovery(issuer: &str) -> AppResult<Value> {
    let url = format!("{issuer}/.well-known/openid-configuration");
    let doc: Value = CLIENT
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::internal(format!("découverte OIDC ({url}) : {e}")))?
        .bytes()
        .await
        .map_err(|e| AppError::internal(e))
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| AppError::internal(format!("découverte OIDC illisible : {e}"))))?;
    if doc["authorization_endpoint"].as_str().is_none() || doc["token_endpoint"].as_str().is_none() {
        return Err(AppError::internal("découverte OIDC incomplète"));
    }
    Ok(doc)
}

pub(super) async fn discovery(cfg: &OidcConfig) -> AppResult<Value> {
    if let Some((issuer, at, v)) = DISCOVERY.lock().unwrap().as_ref() {
        if issuer == &cfg.issuer && at.elapsed() < Duration::from_secs(3600) {
            return Ok(v.clone());
        }
    }
    let doc = fetch_discovery(&cfg.issuer).await?;
    *DISCOVERY.lock().unwrap() = Some((cfg.issuer.clone(), Instant::now(), doc.clone()));
    Ok(doc)
}

#[derive(sqlx::FromRow)]
struct SettingsRow {
    enabled: bool,
    issuer: String,
    client_id: String,
    client_secret: String,
    name: String,
    scopes: String,
    allowed_domains: String,
    auto_create: bool,
    trust_email: bool,
}

async fn settings_row(state: &AppState) -> AppResult<Option<SettingsRow>> {
    Ok(sqlx::query_as(
        "SELECT enabled, issuer, client_id, client_secret, name, scopes, allowed_domains, auto_create, trust_email          FROM sso_settings WHERE id = 1",
    )
    .fetch_optional(&state.db)
    .await?)
}

/// Configuration SSO en vigueur : variables d'environnement si elles sont définies,
/// sinon les réglages de l'administration (s'ils sont activés et complets).
pub async fn current(state: &AppState) -> AppResult<Option<OidcConfig>> {
    if let Some(c) = &state.config.oidc {
        return Ok(Some(c.clone()));
    }
    Ok(settings_row(state).await?.filter(|r| r.enabled && !r.issuer.is_empty() && !r.client_id.is_empty()).map(|r| OidcConfig {
        issuer: r.issuer,
        client_id: r.client_id,
        client_secret: r.client_secret,
        name: r.name,
        scopes: r.scopes,
        allowed_domains: parse_domains(&r.allowed_domains),
        auto_create: r.auto_create,
        trust_email: r.trust_email,
    }))
}

async fn config(state: &AppState) -> AppResult<OidcConfig> {
    current(state).await?.ok_or_else(|| AppError::not_found("Connexion SSO non configurée"))
}

/// Adresse publique du serveur : PUBLIC_URL, sinon déduite de la requête (proxy compris).
pub(crate) fn base_url(state: &AppState, headers: &HeaderMap) -> AppResult<String> {
    if let Some(u) = &state.config.public_url {
        return Ok(u.clone());
    }
    let host = request_host(headers).filter(|h| !h.is_empty()).ok_or_else(|| AppError::bad_request("Hôte inconnu"))?;
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|p| p.split(',').next().unwrap_or("http").trim().to_string())
        .unwrap_or_else(|| "http".into());
    Ok(format!("{proto}://{host}"))
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> String {
    let mut url = reqwest::Url::parse(base).expect("adresse valide");
    url.query_pairs_mut().extend_pairs(pairs);
    url.to_string()
}

fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[derive(Deserialize)]
pub struct StartQuery {
    #[serde(default)]
    client: Option<String>,
    /// Application : origine de la fenêtre où revenir (tauri://localhost, http://tauri.localhost…).
    #[serde(default)]
    origin: Option<String>,
}

/// GET /api/auth/sso/start : part chez le fournisseur.
pub async fn start(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<StartQuery>) -> AppResult<Response> {
    let cfg = &config(&state).await?;
    let base = base_url(&state, &headers)?;
    let app = q.client.as_deref() == Some("app");
    let return_to = if app {
        let origin = q.origin.unwrap_or_default();
        if !origin_allowed(&state, &headers, &origin) {
            fail!(bad_request, "Origine de l'application non autorisée");
        }
        origin.trim_end_matches('/').to_string()
    } else {
        base.clone()
    };
    let doc = discovery(cfg).await?;
    let (state_token, verifier, nonce) = (new_token(), new_token(), new_token());
    sqlx::query("DELETE FROM oidc_logins WHERE created_at < ?").bind(now_ms() - LOGIN_TTL_MS).execute(&state.db).await?;
    sqlx::query("INSERT INTO oidc_logins (state, verifier, nonce, client, return_to, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&state_token)
        .bind(&verifier)
        .bind(&nonce)
        .bind(if app { "app" } else { "web" })
        .bind(&return_to)
        .bind(now_ms())
        .execute(&state.db)
        .await?;
    let challenge = pkce_challenge(&verifier);
    let redirect_uri = format!("{base}/api/auth/sso/callback");
    let url = with_query(
        doc["authorization_endpoint"].as_str().unwrap_or_default(),
        &[
            ("response_type", "code"),
            ("client_id", &cfg.client_id),
            ("redirect_uri", &redirect_uri),
            ("scope", &cfg.scopes),
            ("state", &state_token),
            ("nonce", &nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ],
    );
    // Le retour n'est accepté que dans le navigateur qui a lancé la connexion (cookie court).
    let secure = if state.config.secure_cookies { "; Secure" } else { "" };
    let cookie = format!("{SSO_COOKIE}={state_token}; Path=/api/auth/sso; HttpOnly; SameSite=Lax; Max-Age=600{secure}");
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&url)).into_response())
}

const SSO_COOKIE: &str = "causerie_sso";

fn sso_cookie(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == SSO_COOKIE && !v.is_empty()).then(|| v.to_string())
    })
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// GET /api/auth/sso/callback : retour du fournisseur.
pub async fn callback(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<CallbackQuery>) -> Response {
    let base = base_url(&state, &headers).unwrap_or_default();
    let login: Option<(String, String, String, String)> = match &q.state {
        Some(s) => sqlx::query_as("SELECT verifier, nonce, client, return_to FROM oidc_logins WHERE state = ? AND created_at > ?")
            .bind(s)
            .bind(now_ms() - LOGIN_TTL_MS)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten(),
        None => None,
    };
    if let Some(s) = &q.state {
        let _ = sqlx::query("DELETE FROM oidc_logins WHERE state = ?").bind(s).execute(&state.db).await;
    }
    let Some((verifier, nonce, client, return_to)) = login else {
        return back(&base, Err("Connexion expirée ou invalide : recommencez.".into()));
    };
    // Navigateur : ce retour doit correspondre à la connexion lancée ici même. Sinon quelqu'un pourrait
    // faire ouvrir à une autre personne un lien qui la connecte sur un compte qui n'est pas le sien.
    if client != "app" && sso_cookie(&headers) != q.state {
        return back(&base, Err("Connexion expirée ou invalide : recommencez.".into()));
    }
    if let Some(err) = q.error {
        tracing::warn!("SSO refusé par le fournisseur : {err} {}", q.error_description.unwrap_or_default());
        return back_to(&return_to, client == "app", Err("Connexion refusée par le fournisseur d'identité.".into()));
    }
    let Some(code) = q.code else {
        return back_to(&return_to, client == "app", Err("Réponse du fournisseur incomplète.".into()));
    };
    let result = finish(&state, &base, &code, &verifier, &nonce).await;
    back_to(&return_to, client == "app", result)
}

/// Retour vers la page : `?sso=<code>` en cas de succès, `?sso_error=<message>` sinon.
fn back(return_to: &str, result: Result<String, String>) -> Response {
    back_to(return_to, false, result)
}

/// Comme `back`. Vers l'application, le retour passe par une courte page et non par une redirection :
/// l'adresse de sa fenêtre est en `http://` (tauri.localhost), et Android refuse d'y être redirigé
/// depuis un site en https. Une navigation lancée par la page, elle, est acceptée.
fn back_to(return_to: &str, app: bool, result: Result<String, String>) -> Response {
    let target = format!("{}/", return_to.trim_end_matches('/'));
    let url = match result {
        Ok(code) => with_query(&target, &[("sso", &code)]),
        Err(msg) => with_query(&target, &[("sso_error", &msg)]),
    };
    // Pas de cache, et pas de fuite du code vers d'autres sites.
    let headers = [(header::CACHE_CONTROL, "no-store"), (header::REFERRER_POLICY, "no-referrer")];
    if !app {
        return (headers, Redirect::to(&url)).into_response();
    }
    let href = crate::mail::escape(&url);
    let page = format!(
        "<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta http-equiv=\"refresh\" content=\"0;url={href}\"><title>Causerie</title></head>\
         <body style=\"font-family:system-ui,sans-serif;padding:2rem\"><p>Connexion terminée.</p>\
         <p><a href=\"{href}\">Revenir dans Causerie</a></p></body></html>"
    );
    (headers, axum::response::Html(page)).into_response()
}

/// Échange le code, vérifie l'identité, trouve ou crée le compte ; renvoie le code à usage unique.
async fn finish(state: &AppState, base: &str, code: &str, verifier: &str, nonce: &str) -> Result<String, String> {
    let internal = |e: AppError| {
        tracing::error!("SSO : {}", e.message);
        "Erreur pendant la connexion SSO.".to_string()
    };
    let cfg = &config(state).await.map_err(internal)?;
    let doc = discovery(cfg).await.map_err(internal)?;
    let redirect_uri = format!("{base}/api/auth/sso/callback");
    let resp = CLIENT
        .post(doc["token_endpoint"].as_str().unwrap_or_default())
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &redirect_uri),
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|e| internal(AppError::internal(format!("jeton : {e}"))))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(internal(AppError::internal(format!("jeton refusé ({status}) : {}", body.chars().take(300).collect::<String>()))));
    }
    let raw = resp.bytes().await.map_err(|e| internal(AppError::internal(e)))?;
    let tokens: Value = serde_json::from_slice(&raw).map_err(|e| internal(AppError::internal(e)))?;
    let id_token = tokens["id_token"].as_str().ok_or_else(|| internal(AppError::internal("pas d'id_token")))?;
    let issuer = doc["issuer"].as_str().unwrap_or(&cfg.issuer);
    let claims = check_id_token(id_token, issuer, &cfg.client_id, nonce).map_err(|e| internal(AppError::internal(e)))?;
    let user_id = find_or_create(state, cfg, issuer, &claims).await?;
    let who = get_user(state, user_id).await.ok().flatten().map(|u| u.username).unwrap_or_else(|| format!("compte {user_id}"));
    tracing::info!("SSO : connexion de {who} (compte {user_id})");
    tracing::debug!("SSO : {who} : jeton d'identité : {claims}");
    // Groupes : dans le jeton d'identité le plus souvent ; sinon userinfo, puis le jeton d'accès
    // (Keycloak peut ne les mettre que là). Tous sont reçus directement du fournisseur, en HTTPS.
    let claim = super::groups::sso_claim(state).await.map_err(internal)?;
    let mut extra: Vec<(&str, Value)> = Vec::new();
    if super::groups::claim_values(&claims, &claim).is_none() {
        if let Some(access) = tokens["access_token"].as_str() {
            if let Some(info) = userinfo(&doc, access).await {
                tracing::debug!("SSO : {who} : userinfo : {info}");
                extra.push(("userinfo", info));
            }
            if let Some(payload) = jwt_payload(access) {
                tracing::debug!("SSO : {who} : jeton d'accès : {payload}");
                extra.push(("jeton d'accès", payload));
            }
        }
    }
    let mut sources: Vec<(&str, &Value)> = vec![("jeton d'identité", &claims)];
    sources.extend(extra.iter().map(|(label, v)| (*label, v)));
    let report = match super::groups::sync_sso(state, user_id, &who, &sources).await {
        Ok(r) => serde_json::to_string(&r).ok(),
        Err(e) => {
            tracing::error!("SSO : {who} : synchronisation des groupes : {}", e.message);
            None
        }
    };
    // Plan B de la synchronisation périodique : garder le jeton de renouvellement, s'il y en a un.
    if let Some(refresh) = tokens["refresh_token"].as_str().filter(|t| !t.is_empty()) {
        if super::ssosync::keeps_refresh_tokens(state).await {
            super::ssosync::store_refresh_token(state, user_id, refresh).await;
        }
    }
    let one_time = new_token();
    sqlx::query("DELETE FROM oidc_codes WHERE created_at < ?").bind(now_ms() - CODE_TTL_MS).execute(&state.db).await.ok();
    sqlx::query("INSERT INTO oidc_codes (code, user_id, report, created_at) VALUES (?, ?, ?, ?)")
        .bind(&one_time)
        .bind(user_id)
        .bind(report)
        .bind(now_ms())
        .execute(&state.db)
        .await
        .map_err(|e| internal(e.into()))?;
    Ok(one_time)
}

/// Informations du compte lues chez le fournisseur (point « userinfo »), s'il en propose un.
pub(super) async fn userinfo(doc: &Value, access_token: &str) -> Option<Value> {
    let url = doc["userinfo_endpoint"].as_str()?;
    match CLIENT.get(url).bearer_auth(access_token).send().await.and_then(|r| r.error_for_status()) {
        Ok(r) => r.bytes().await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object),
        Err(e) => {
            tracing::warn!("SSO : userinfo illisible ({url}) : {e}");
            None
        }
    }
}

/// Contenu d'un jeton au format JWT (le jeton d'accès de Keycloak, par exemple) ; `None` s'il est opaque.
pub(super) fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let raw = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Value>(&raw).ok().filter(Value::is_object)
}

/// Lit et vérifie le jeton d'identité (émetteur, audience, expiration, nonce).
pub fn check_id_token(token: &str, issuer: &str, client_id: &str, nonce: &str) -> Result<Value, String> {
    let payload = token.split('.').nth(1).ok_or("jeton mal formé")?;
    let raw = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).map_err(|_| "jeton illisible")?;
    let claims: Value = serde_json::from_slice(&raw).map_err(|_| "jeton illisible")?;
    let same = |a: &str, b: &str| a.trim_end_matches('/') == b.trim_end_matches('/');
    if !same(claims["iss"].as_str().unwrap_or(""), issuer) {
        return Err(format!("émetteur inattendu : {}", claims["iss"]));
    }
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(list) => list.iter().any(|a| a.as_str() == Some(client_id)),
        _ => false,
    };
    if !aud_ok {
        return Err("audience inattendue".into());
    }
    if claims["exp"].as_i64().unwrap_or(0) * 1000 < now_ms() - 60_000 {
        return Err("jeton expiré".into());
    }
    if claims["nonce"].as_str() != Some(nonce) {
        return Err("nonce invalide".into());
    }
    if claims["sub"].as_str().unwrap_or("").is_empty() {
        return Err("identité sans sujet (sub)".into());
    }
    Ok(claims)
}

/// Email reconnu comme fiable : vérifié par le fournisseur, ou fournisseur déclaré de confiance.
fn verified_email(cfg: &OidcConfig, claims: &Value) -> Option<String> {
    let verified = claims["email_verified"].as_bool().unwrap_or(false)
        || claims["email_verified"].as_str() == Some("true")
        || cfg.trust_email;
    if !verified {
        return None;
    }
    let raw = claims["email"].as_str().or_else(|| {
        // Microsoft Entra : l'adresse est souvent dans preferred_username.
        claims["preferred_username"].as_str().filter(|p| cfg.trust_email && p.contains('@'))
    })?;
    let e = raw.trim().to_lowercase();
    (e.contains('@') && e.len() <= 255).then_some(e)
}

fn domain_allowed(cfg: &OidcConfig, email: Option<&str>) -> bool {
    if cfg.allowed_domains.is_empty() {
        return true;
    }
    email
        .and_then(|e| e.rsplit_once('@'))
        .is_some_and(|(_, d)| cfg.allowed_domains.iter().any(|a| a == d))
}

/// Identifiant Causerie proposé : lettres, chiffres, . _ - ; 2 à 32 caractères.
pub fn username_from(claims: &Value) -> String {
    let source = claims["preferred_username"]
        .as_str()
        .or_else(|| claims["email"].as_str())
        .or_else(|| claims["name"].as_str())
        .unwrap_or("utilisateur");
    let local = source.split('@').next().unwrap_or(source);
    let mut name: String = local
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') => c,
            _ => '.',
        })
        .collect();
    name = name.trim_matches('.').chars().take(28).collect();
    if name.chars().count() < 2 {
        name = format!("utilisateur{name}");
    }
    name
}

async fn find_or_create(state: &AppState, cfg: &OidcConfig, issuer: &str, claims: &Value) -> Result<i64, String> {
    let db_err = |e: sqlx::Error| {
        tracing::error!("SSO : {e}");
        "Erreur pendant la connexion SSO.".to_string()
    };
    let subject = claims["sub"].as_str().unwrap_or_default();
    let email = verified_email(cfg, claims);
    if !domain_allowed(cfg, email.as_deref()) {
        return Err("Ce compte n'appartient pas à un domaine autorisé sur ce serveur.".into());
    }
    // 1. Identité déjà connue.
    let mut user_id: Option<i64> = sqlx::query_scalar("SELECT user_id FROM user_identities WHERE issuer = ? AND subject = ?")
        .bind(issuer)
        .bind(subject)
        .fetch_optional(&state.db)
        .await
        .map_err(db_err)?;
    // 2. Compte existant avec la même adresse email vérifiée.
    if user_id.is_none() {
        if let Some(e) = &email {
            let found: Option<(i64, bool)> = sqlx::query_as("SELECT id, totp_secret IS NOT NULL FROM users WHERE email = ? AND email_verified")
                .bind(e)
                .fetch_optional(&state.db)
                .await
                .map_err(db_err)?;
            // Un compte protégé par la double authentification n'est pas rattaché sur la seule foi de l'adresse.
            if found.is_some_and(|(_, protected)| protected) {
                return Err("Ce compte est protégé par la double authentification : connectez-vous avec votre mot de passe.".into());
            }
            user_id = found.map(|(id, _)| id);
        }
    }
    // 3. Nouveau compte.
    if user_id.is_none() {
        if !cfg.auto_create {
            return Err("Aucun compte Causerie ne correspond : demandez à un administrateur de vous en créer un.".into());
        }
        let display = claims["name"]
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                let full = format!("{} {}", claims["given_name"].as_str().unwrap_or(""), claims["family_name"].as_str().unwrap_or(""));
                Some(full.trim().to_string()).filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| username_from(claims));
        let base = username_from(claims);
        let mut created = None;
        for n in 1..50 {
            let candidate = if n == 1 { base.clone() } else { format!("{base}{n}") };
            match create_sso_user(state, &candidate, &display, email.clone()).await {
                Ok(id) => {
                    created = Some(id);
                    break;
                }
                Err(e) if e.status == axum::http::StatusCode::CONFLICT && e.message.contains("identifiant") => continue,
                Err(e) => {
                    tracing::error!("SSO, création du compte : {}", e.message);
                    return Err("Impossible de créer le compte.".into());
                }
            }
        }
        user_id = Some(created.ok_or("Impossible de trouver un identifiant libre.")?);
    }
    let user_id = user_id.expect("compte");
    sqlx::query("INSERT IGNORE INTO user_identities (issuer, subject, user_id, created_at) VALUES (?, ?, ?, ?)")
        .bind(issuer)
        .bind(subject)
        .bind(user_id)
        .bind(now_ms())
        .execute(&state.db)
        .await
        .map_err(db_err)?;
    let user = get_user(state, user_id).await.map_err(|e| e.message)?.ok_or("Compte introuvable.")?;
    if user.disabled {
        return Err("Ce compte est désactivé.".into());
    }
    Ok(user_id)
}

#[derive(Deserialize)]
pub struct Exchange {
    code: String,
    #[serde(default)]
    client: Option<String>,
}

/// POST /api/auth/sso/exchange : code à usage unique -> session.
pub async fn exchange(State(state): State<AppState>, body: Bytes) -> AppResult<Response> {
    let input: Exchange = parse(&body)?;
    let row: Option<(i64, Option<String>)> = sqlx::query_as("SELECT user_id, report FROM oidc_codes WHERE code = ? AND created_at > ?")
        .bind(&input.code)
        .bind(now_ms() - CODE_TTL_MS)
        .fetch_optional(&state.db)
        .await?;
    sqlx::query("DELETE FROM oidc_codes WHERE code = ?").bind(&input.code).execute(&state.db).await?;
    let Some((user_id, report)) = row else { fail!(unauthorized, "Connexion expirée : recommencez.") };
    let Some(user) = get_user(&state, user_id).await? else { fail!(unauthorized, "Compte introuvable") };
    if user.disabled {
        fail!(forbidden, "Ce compte est désactivé");
    }
    super::audit::log(&state, user.id, "auth.login_sso", "", json!({})).await;
    let report = report.and_then(|r| serde_json::from_str::<Value>(&r).ok());
    sso_session(&state, &user, input.client.as_deref() == Some("app"), report).await
}

// ---------------------------------------------------------------------------
// Administration
// ---------------------------------------------------------------------------

/// GET /api/admin/sso : réglages (le secret n'est jamais renvoyé).
pub async fn admin_get(State(state): State<AppState>, _admin: AdminUser, headers: HeaderMap) -> AppResult<Json<Value>> {
    let callback = base_url(&state, &headers).map(|b| format!("{b}/api/auth/sso/callback")).ok();
    if let Some(c) = &state.config.oidc {
        return Ok(Json(json!({
            "source": "env", "enabled": true, "issuer": c.issuer, "clientId": c.client_id,
            "hasSecret": !c.client_secret.is_empty(), "name": c.name, "scopes": c.scopes,
            "allowedDomains": c.allowed_domains.join(", "), "autoCreate": c.auto_create,
            "trustEmail": c.trust_email, "callbackUrl": callback,
        })));
    }
    let r = settings_row(&state).await?;
    Ok(Json(match r {
        Some(r) => json!({
            "source": "admin", "enabled": r.enabled, "issuer": r.issuer, "clientId": r.client_id,
            "hasSecret": !r.client_secret.is_empty(), "name": r.name, "scopes": r.scopes,
            "allowedDomains": r.allowed_domains, "autoCreate": r.auto_create,
            "trustEmail": r.trust_email, "callbackUrl": callback,
        }),
        None => json!({
            "source": "admin", "enabled": false, "issuer": "", "clientId": "", "hasSecret": false,
            "name": "SSO", "scopes": "openid email profile", "allowedDomains": "",
            "autoCreate": true, "trustEmail": false, "callbackUrl": callback,
        }),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInput {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    issuer: String,
    #[serde(default)]
    client_id: String,
    /// Absent ou vide : le secret enregistré est conservé.
    #[serde(default)]
    client_secret: Option<String>,
    #[serde(default)]
    clear_secret: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    scopes: String,
    #[serde(default)]
    allowed_domains: String,
    #[serde(default = "yes")]
    auto_create: bool,
    #[serde(default)]
    trust_email: bool,
}

fn yes() -> bool {
    true
}

fn clean_issuer(raw: &str) -> AppResult<String> {
    let issuer = raw.trim().trim_end_matches('/').to_string();
    if issuer.is_empty() {
        return Ok(issuer);
    }
    if issuer.chars().count() > 255 {
        fail!(bad_request, "Adresse du fournisseur trop longue");
    }
    let url = reqwest::Url::parse(&issuer).map_err(|_| AppError::bad_request("Adresse du fournisseur invalide"))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        fail!(bad_request, "L'adresse du fournisseur doit commencer par https://");
    }
    Ok(issuer)
}

/// PUT /api/admin/sso
pub async fn admin_save(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    if state.config.oidc.is_some() {
        fail!(conflict, "Le SSO est réglé par les variables d'environnement OIDC_* du serveur : retirez-les pour le régler ici");
    }
    let input: SettingsInput = parse(&body)?;
    let issuer = clean_issuer(&input.issuer)?;
    let client_id = trimmed(&input.client_id, 255, "Identifiant client")?;
    let name = match trimmed(&input.name, 64, "Nom")? {
        n if n.is_empty() => "SSO".to_string(),
        n => n,
    };
    let scopes = match trimmed(&input.scopes, 255, "Portées")? {
        s if s.is_empty() => "openid email profile".to_string(),
        s if !s.split_whitespace().any(|x| x == "openid") => format!("openid {s}"),
        s => s,
    };
    let domains = parse_domains(&input.allowed_domains).join(", ");
    if domains.chars().count() > 1024 {
        fail!(bad_request, "Liste de domaines trop longue");
    }
    let new_secret = input.client_secret.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if new_secret.is_some_and(|s| s.chars().count() > 512) {
        fail!(bad_request, "Secret trop long");
    }
    if input.enabled && (issuer.is_empty() || client_id.is_empty()) {
        fail!(bad_request, "Pour activer le SSO, indiquez l'adresse du fournisseur et l'identifiant client");
    }
    let old = settings_row(&state).await?;
    let secret = match (new_secret, input.clear_secret) {
        (Some(s), _) => s.to_string(),
        (None, true) => String::new(),
        (None, false) => old.map(|o| o.client_secret).unwrap_or_default(),
    };
    sqlx::query(
        "INSERT INTO sso_settings (id, enabled, issuer, client_id, client_secret, name, scopes, allowed_domains, auto_create, trust_email, updated_at) \
         VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE enabled = VALUES(enabled), issuer = VALUES(issuer), client_id = VALUES(client_id), \
         client_secret = VALUES(client_secret), name = VALUES(name), scopes = VALUES(scopes), \
         allowed_domains = VALUES(allowed_domains), auto_create = VALUES(auto_create), \
         trust_email = VALUES(trust_email), updated_at = VALUES(updated_at)",
    )
    .bind(input.enabled)
    .bind(&issuer)
    .bind(&client_id)
    .bind(&secret)
    .bind(&name)
    .bind(&scopes)
    .bind(&domains)
    .bind(input.auto_create)
    .bind(input.trust_email)
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    *DISCOVERY.lock().unwrap() = None;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct TestInput {
    #[serde(default)]
    issuer: String,
}

/// POST /api/admin/sso/test : vérifie que le fournisseur répond (découverte OpenID).
pub async fn admin_test(_admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: TestInput = parse(&body)?;
    let issuer = clean_issuer(&input.issuer)?;
    if issuer.is_empty() {
        fail!(bad_request, "Indiquez l'adresse du fournisseur");
    }
    match fetch_discovery(&issuer).await {
        Ok(doc) => {
            let announced = doc["issuer"].as_str().unwrap_or_default().trim_end_matches('/').to_string();
            Ok(Json(json!({
                "ok": true,
                "issuerMatches": announced == issuer,
                "announcedIssuer": announced,
            })))
        }
        Err(e) => Ok(Json(json!({ "ok": false, "error": e.message }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn token(claims: Value) -> String {
        format!("eyJhbGciOiJSUzI1NiJ9.{}.signature", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    #[test]
    fn verification_du_jeton() {
        let exp = now_ms() / 1000 + 300;
        let good = json!({ "iss": "https://idp.test/", "aud": ["causerie"], "exp": exp, "nonce": "n1", "sub": "42" });
        assert!(check_id_token(&token(good.clone()), "https://idp.test", "causerie", "n1").is_ok());
        assert!(check_id_token(&token(good.clone()), "https://autre.test", "causerie", "n1").is_err());
        assert!(check_id_token(&token(good.clone()), "https://idp.test", "autre", "n1").is_err());
        assert!(check_id_token(&token(good), "https://idp.test", "causerie", "n2").is_err());
        let old = json!({ "iss": "https://idp.test", "aud": "causerie", "exp": 1000, "nonce": "n1", "sub": "42" });
        assert!(check_id_token(&token(old), "https://idp.test", "causerie", "n1").is_err());
    }

    #[test]
    fn identifiants() {
        assert_eq!(username_from(&json!({ "preferred_username": "Hélène.Dupré@opens.fr" })), "helene.dupre");
        assert_eq!(username_from(&json!({ "email": "a@b.c" })), "utilisateura");
        assert_eq!(username_from(&json!({ "name": "Jean Paul" })), "jean.paul");
    }
}
