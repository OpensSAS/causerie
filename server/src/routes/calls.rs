//! Appels audio et vidéo avec Jitsi Meet (logiciel libre de visioconférence) : le service public
//! meet.jit.si ou votre propre serveur Jitsi. Causerie ne transporte pas l'audio ni la vidéo :
//! il crée la salle, l'annonce dans la conversation et ouvre Jitsi pour chacun.
//!
//! Serveur Jitsi protégé par jeton (JWT) : avec l'identifiant et le secret de l'application,
//! Causerie signe pour chaque participant un jeton à son nom, valable 2 heures.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;

use super::{
    check_can_post, parse,
    publish::{publish, Author, Post},
    require_member, trimmed,
};
use crate::{
    auth::{AdminUser, AuthUser},
    error::{AppError, AppResult},
    fail,
    model::{get_message, hydrate_message},
    realtime::send_to_room,
    state::{now_ms, AppState},
};

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default = "default_url")]
    base_url: String,
    /// Serveur Jitsi avec authentification par jeton.
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    app_secret: String,
}

fn yes() -> bool {
    true
}
fn default_url() -> String {
    "https://meet.jit.si".into()
}

async fn load(state: &AppState) -> AppResult<Settings> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'calls'").fetch_optional(&state.db).await?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Settings {
        enabled: true,
        base_url: default_url(),
        app_id: String::new(),
        app_secret: String::new(),
    }))
}

fn public_json(s: &Settings) -> Value {
    json!({ "enabled": s.enabled, "baseUrl": s.base_url, "appId": s.app_id, "hasSecret": !s.app_secret.is_empty() })
}

/// GET /api/calls/config : les appels sont-ils proposés ?
pub async fn config(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Value>> {
    let s = load(&state).await?;
    Ok(Json(json!({ "enabled": s.enabled, "baseUrl": s.base_url })))
}

/// GET /api/admin/calls
pub async fn admin_get(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    Ok(Json(public_json(&load(&state).await?)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInput {
    enabled: bool,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    app_id: String,
    /// Absent : garder le secret enregistré ; vide : l'effacer.
    app_secret: Option<String>,
}

/// PUT /api/admin/calls
pub async fn admin_save(State(state): State<AppState>, admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: SettingsInput = parse(&body)?;
    let mut s = load(&state).await?;
    let url = trimmed(&input.base_url, 200, "Adresse")?.trim_end_matches('/').to_string();
    let url = if url.is_empty() { default_url() } else { url };
    if !(url.starts_with("https://") || url.starts_with("http://localhost")) || url.contains(['?', '#', ' ']) {
        fail!(bad_request, "Adresse du serveur Jitsi invalide (https://…)");
    }
    s.enabled = input.enabled;
    s.base_url = url;
    s.app_id = trimmed(&input.app_id, 100, "Identifiant d'application")?;
    if let Some(secret) = input.app_secret {
        s.app_secret = trimmed(&secret, 200, "Secret")?;
    }
    if !s.app_id.is_empty() && s.app_secret.is_empty() {
        fail!(bad_request, "Avec un identifiant d'application, le secret est obligatoire");
    }
    sqlx::query("INSERT INTO site_settings (name, value) VALUES ('calls', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
        .bind(serde_json::to_string(&s).expect("json"))
        .execute(&state.db)
        .await?;
    state.hub.broadcast(&json!({ "type": "calls.updated", "enabled": s.enabled, "baseUrl": s.base_url })).await;
    admin_get(State(state), admin).await
}

/// Nom de salle Jitsi impossible à deviner : dérivé du salon et d'un secret du serveur.
fn room_name(state: &AppState, room_id: i64, at: i64) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&state.file_key).expect("clé HMAC");
    mac.update(format!("call:{room_id}:{at}").as_bytes());
    format!("causerie-{}", hex::encode(&mac.finalize().into_bytes()[..12]))
}

#[derive(Deserialize)]
pub struct StartInput {
    /// « video » (par défaut) ou « audio » (caméra coupée à l'arrivée).
    #[serde(default)]
    kind: Option<String>,
}

/// POST /api/rooms/{id}/call : lance un appel, annoncé par un message dans la conversation.
pub async fn start(State(state): State<AppState>, user: AuthUser, Path(room_id): Path<i64>, body: Bytes) -> AppResult<Response> {
    let input: StartInput = if body.is_empty() { StartInput { kind: None } } else { parse(&body)? };
    let s = load(&state).await?;
    if !s.enabled {
        fail!(forbidden, "Les appels sont désactivés sur ce serveur");
    }
    let (room, member) = require_member(&state, room_id, user.id).await?;
    check_can_post(&user, &room, &member, false)?;
    let audio = input.kind.as_deref() == Some("audio");
    let name = room_name(&state, room_id, now_ms());
    let message = publish(
        &state,
        Post::text(room_id, None, if audio { "a lancé un appel audio" } else { "a lancé un appel vidéo" }, Author::User(user.id)),
    )
    .await?;
    let id = message["id"].as_i64().ok_or_else(|| AppError::internal("message d'appel"))?;
    let stored = if audio { format!("{name}#audio") } else { name };
    sqlx::query("UPDATE messages SET call_room = ? WHERE id = ?").bind(&stored).bind(id).execute(&state.db).await?;
    let m = hydrate_message(&state, id).await?.ok_or_else(|| AppError::internal("message d'appel"))?;
    send_to_room(&state, room_id, &json!({ "type": "message.updated", "message": m }), None).await;
    let join = join_url(&state, &s, &user, &stored).await?;
    Ok((StatusCode::CREATED, Json(json!({ "message": m, "url": join }))).into_response())
}

/// POST /api/messages/{id}/call/join : adresse pour rejoindre l'appel (avec jeton si besoin).
pub async fn join(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let s = load(&state).await?;
    if !s.enabled {
        fail!(forbidden, "Les appels sont désactivés sur ce serveur");
    }
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Appel introuvable") };
    let Some(call) = msg.call_room.clone() else { fail!(not_found, "Appel introuvable") };
    require_member(&state, msg.room_id, user.id).await?;
    Ok(Json(json!({ "url": join_url(&state, &s, &user, &call).await? })))
}

async fn join_url(state: &AppState, s: &Settings, user: &AuthUser, stored: &str) -> AppResult<String> {
    let (room, audio) = match stored.split_once('#') {
        Some((r, "audio")) => (r, true),
        _ => (stored, false),
    };
    let mut url = format!("{}/{room}", s.base_url);
    if !s.app_id.is_empty() {
        let email: Option<String> = sqlx::query_scalar("SELECT email FROM users WHERE id = ?").bind(user.id).fetch_one(&state.db).await?;
        let now = now_ms() / 1000;
        let host = s.base_url.trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or("").to_string();
        let claims = json!({
            "aud": "jitsi", "iss": s.app_id, "sub": host, "room": room,
            "iat": now, "nbf": now - 10, "exp": now + 7200,
            "context": { "user": { "id": user.id.to_string(), "name": user.display_name, "email": email.unwrap_or_default() } },
        });
        let token = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(s.app_secret.as_bytes()),
        )
        .map_err(AppError::internal)?;
        url.push_str(&format!("?jwt={token}"));
    }
    // Réglages Jitsi passés dans l'ancre : nom affiché, caméra coupée pour un appel audio.
    let name = crate::model::percent_encode(&format!("\"{}\"", user.display_name.replace('"', "")));
    url.push_str(&format!("#userInfo.displayName={name}&config.prejoinConfig.enabled=false"));
    if audio {
        url.push_str("&config.startWithVideoMuted=true");
    }
    Ok(url)
}
