//! Webhooks, gérés par les administrateurs.
//!
//! - Entrant : un outil (n8n, Gitea, supervision…) publie dans un canal en appelant
//!   `POST /api/hooks/<jeton>` avec `{"text": "..."}` (format compatible Slack / Rocket.Chat).
//! - Sortant : chaque nouveau message d'un canal est envoyé en JSON à une adresse, signé
//!   (en-tête `X-Causerie-Signature: sha256=<hmac>`). Si l'outil répond `{"text": "..."}`,
//!   la réponse est publiée dans le canal, au même endroit (canal ou fil).
//!
//! Les messages publiés par un webhook ne déclenchent jamais de webhook sortant (pas de boucle).

use std::{sync::LazyLock, time::Duration};

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use hmac::{Hmac, Mac};
use sha2::Sha256;

use super::{
    ok, parse,
    publish::{publish, Author, Post},
    trimmed,
};
use crate::{
    auth::{new_token, AdminUser},
    error::{AppError, AppResult},
    fail,
    model::get_room,
    state::{now_ms, AppState},
};

const MAX_RESPONSE_BYTES: usize = 64 * 1024;

pub(super) static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Causerie-Webhook/1.0")
        .build()
        .expect("client HTTP")
});

/* Signature ---------------------------------------------------------------- */

/// HMAC-SHA256 (RFC 2104), pour signer le corps envoyé aux webhooks sortants.
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("toute longueur de clé convient");
    mac.update(msg);
    mac.finalize().into_bytes().into()
}

/* Publication au nom d'un webhook ----------------------------------------- */

/// Publie un message au nom d'un webhook (entrant, ou réponse d'un webhook sortant).
pub async fn post_as_bot(
    state: &AppState,
    room_id: i64,
    parent_id: Option<i64>,
    text: &str,
    webhook_id: i64,
    name: &str,
) -> AppResult<Value> {
    let Some(room) = get_room(state, room_id).await? else { fail!(not_found, "Canal introuvable") };
    if room.archived {
        fail!(forbidden, "Ce canal est archivé : on ne peut plus y écrire");
    }
    if text.trim().is_empty() {
        fail!(bad_request, "Texte vide");
    }
    publish(state, Post::text(room_id, parent_id, text, Author::Named { webhook_id: Some(webhook_id), name })).await
}

/* Webhook entrant ------------------------------------------------------------ */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingPayload {
    text: Option<String>,
    body: Option<String>,
    /// Nom affiché à la place de celui du webhook.
    username: Option<String>,
    /// Répondre dans le fil de ce message.
    #[serde(alias = "threadId")]
    parent_id: Option<i64>,
}

/// POST /api/hooks/{token} : publication par un outil externe (pas de session : le jeton suffit).
pub async fn incoming(State(state): State<AppState>, Path(token): Path<String>, body: Bytes) -> AppResult<Response> {
    let hook: Option<(i64, i64, String)> =
        sqlx::query_as("SELECT id, room_id, name FROM webhooks WHERE token = ? AND kind = 'in' AND enabled")
            .bind(&token)
            .fetch_optional(&state.db)
            .await?;
    let Some((hook_id, room_id, name)) = hook else { fail!(not_found, "Webhook inconnu ou désactivé") };
    let input: IncomingPayload = parse(&body)?;
    let text = input.text.or(input.body).unwrap_or_default();
    let display = match input.username.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => trimmed(u, 80, "Nom")?,
        None => name,
    };
    let message = post_as_bot(&state, room_id, input.parent_id, &text, hook_id, &display).await?;
    record(&state, hook_id, "Message reçu").await;
    Ok((StatusCode::CREATED, Json(json!({ "ok": true, "messageId": message["id"] }))).into_response())
}

/* Webhook sortant ------------------------------------------------------------ */

async fn record(state: &AppState, hook_id: i64, status: &str) {
    let status: String = status.chars().take(250).collect();
    let _ = sqlx::query("UPDATE webhooks SET last_at = ?, last_status = ? WHERE id = ?")
        .bind(now_ms())
        .bind(status)
        .bind(hook_id)
        .execute(&state.db)
        .await;
}

/// Mot déclencheur trouvé en tête du message (liste vide : tous les messages).
fn trigger_word(words: &str, body: &str) -> Option<Option<String>> {
    let list: Vec<String> = words
        .split([',', ' '])
        .map(|w| w.trim().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if list.is_empty() {
        return Some(None);
    }
    let first = body.split_whitespace().next()?.to_lowercase();
    list.into_iter().find(|w| *w == first).map(Some)
}

/// Après chaque nouveau message d'un utilisateur : appelle les webhooks sortants du canal.
pub fn fire_outgoing(state: &AppState, message: &Value) {
    if message["user"]["bot"].as_bool() == Some(true) {
        return;
    }
    let state = state.clone();
    let message = message.clone();
    tokio::spawn(async move {
        let Some(room_id) = message["roomId"].as_i64() else { return };
        let hooks: Vec<(i64, String, String, String, String)> = sqlx::query_as(
            "SELECT id, name, token, url, trigger_words FROM webhooks WHERE kind = 'out' AND enabled AND room_id = ?",
        )
        .bind(room_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
        if hooks.is_empty() {
            return;
        }
        let room_name = get_room(&state, room_id).await.ok().flatten().and_then(|r| r.name).unwrap_or_default();
        let body = message["body"].as_str().unwrap_or("");
        for (id, name, secret, url, words) in hooks {
            let Some(word) = trigger_word(&words, body) else { continue };
            let payload = payload(&state, id, &name, room_id, &room_name, &message, word);
            deliver(&state, id, &name, &secret, &url, &payload, Some(&message)).await;
        }
    });
}

fn payload(state: &AppState, hook_id: i64, hook_name: &str, room_id: i64, room_name: &str, message: &Value, word: Option<String>) -> Value {
    let url = state.config.public_url.as_ref().map(|base| format!("{base}/?m={}", message["id"]));
    json!({
        "event": "message.created",
        "webhook": { "id": hook_id, "name": hook_name },
        "room": { "id": room_id, "name": room_name },
        "message": {
            "id": message["id"],
            "body": message["body"],
            "parentId": message["parentId"],
            "createdAt": message["createdAt"],
            "attachments": message["attachments"],
            "url": url,
        },
        "user": message["user"],
        "triggerWord": word,
    })
}

/// Envoie le JSON signé ; publie la réponse `{"text": ...}` si `reply_to` est donné.
async fn deliver(state: &AppState, id: i64, name: &str, secret: &str, url: &str, payload: &Value, reply_to: Option<&Value>) -> String {
    let raw = payload.to_string();
    let signature = hex::encode(hmac_sha256(secret.as_bytes(), raw.as_bytes()));
    let sent = CLIENT
        .post(url)
        .header("content-type", "application/json")
        .header("x-causerie-event", "message.created")
        .header("x-causerie-signature", format!("sha256={signature}"))
        .body(raw)
        .send()
        .await;
    let status = match sent {
        Err(e) => format!("Échec : {}", if e.is_timeout() { "délai dépassé".to_string() } else { e.to_string() }),
        Ok(resp) => {
            let code = resp.status();
            let label = format!("{} {}", code.as_u16(), code.canonical_reason().unwrap_or(""));
            if code.is_success() {
                if let Some(message) = reply_to {
                    reply(state, id, name, message, resp).await;
                }
            }
            label.trim().to_string()
        }
    };
    record(state, id, &status).await;
    status
}

/// Réponse de l'outil : `{"text": "...", "username": "..."}` publiée là où était le message.
async fn reply(state: &AppState, id: i64, name: &str, message: &Value, resp: reqwest::Response) {
    let mut resp = resp;
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if buf.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return;
        }
        buf.extend_from_slice(&chunk);
    }
    let Ok(answer) = serde_json::from_slice::<Value>(&buf) else { return };
    let Some(text) = answer["text"].as_str().filter(|t| !t.trim().is_empty()) else { return };
    let display: String = answer["username"].as_str().map(str::trim).filter(|u| !u.is_empty()).unwrap_or(name).chars().take(80).collect();
    let (Some(room_id), parent) = (message["roomId"].as_i64(), message["parentId"].as_i64()) else { return };
    if let Err(e) = post_as_bot(state, room_id, parent, text, id, &display).await {
        record(state, id, &format!("Réponse non publiée : {}", e.message)).await;
    }
}

/* Administration ------------------------------------------------------------- */

fn hook_json(row: &HookRow) -> Value {
    json!({
        "id": row.id,
        "kind": row.kind,
        "roomId": row.room_id,
        "roomName": row.room_name,
        "name": row.name,
        // Entrant : adresse à donner à l'outil ; sortant : secret pour vérifier la signature.
        "path": if row.kind == "in" { Some(format!("/api/hooks/{}", row.token)) } else { None },
        "secret": if row.kind == "out" { Some(row.token.clone()) } else { None },
        "url": row.url,
        "triggerWords": row.trigger_words,
        "enabled": row.enabled,
        "createdAt": row.created_at,
        "lastAt": row.last_at,
        "lastStatus": row.last_status,
    })
}

#[derive(sqlx::FromRow)]
struct HookRow {
    id: i64,
    kind: String,
    room_id: i64,
    room_name: String,
    name: String,
    token: String,
    url: String,
    trigger_words: String,
    enabled: bool,
    created_at: i64,
    last_at: Option<i64>,
    last_status: String,
}

const HOOK_SELECT: &str = "SELECT w.id, w.kind, w.room_id, COALESCE(r.name, '') AS room_name, w.name, w.token, w.url, w.trigger_words,
    w.enabled, w.created_at, w.last_at, w.last_status FROM webhooks w JOIN rooms r ON r.id = w.room_id";

async fn get_hook(state: &AppState, id: i64) -> AppResult<HookRow> {
    sqlx::query_as(&format!("{HOOK_SELECT} WHERE w.id = ?"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Webhook introuvable"))
}

/// GET /api/admin/webhooks
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let rows: Vec<HookRow> = sqlx::query_as(&format!("{HOOK_SELECT} ORDER BY w.id DESC")).fetch_all(&state.db).await?;
    Ok(Json(json!({ "webhooks": rows.iter().map(hook_json).collect::<Vec<_>>() })))
}

fn check_url(url: &str) -> AppResult<String> {
    let url = url.trim();
    if url.len() > 500 {
        fail!(bad_request, "Adresse trop longue");
    }
    match reqwest::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => Ok(url.to_string()),
        _ => fail!(bad_request, "Adresse invalide (http:// ou https://)"),
    }
}

async fn check_room(state: &AppState, room_id: i64) -> AppResult<()> {
    match get_room(state, room_id).await? {
        Some(r) if r.kind != "dm" => Ok(()),
        _ => fail!(bad_request, "Canal introuvable (les messages directs n'ont pas de webhooks)"),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewHook {
    kind: String,
    room_id: i64,
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    trigger_words: String,
}

/// POST /api/admin/webhooks
pub async fn create(State(state): State<AppState>, AdminUser(admin): AdminUser, body: Bytes) -> AppResult<Response> {
    let input: NewHook = parse(&body)?;
    if !matches!(input.kind.as_str(), "in" | "out") {
        fail!(bad_request, "Type de webhook inconnu");
    }
    let name = trimmed(&input.name, 80, "Nom")?;
    if name.is_empty() {
        fail!(bad_request, "Nom vide");
    }
    check_room(&state, input.room_id).await?;
    let url = if input.kind == "out" { check_url(&input.url)? } else { String::new() };
    let words = trimmed(&input.trigger_words, 255, "Mots déclencheurs")?;
    let id = sqlx::query(
        "INSERT INTO webhooks (kind, room_id, name, token, url, trigger_words, created_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&input.kind)
    .bind(input.room_id)
    .bind(&name)
    .bind(new_token())
    .bind(&url)
    .bind(&words)
    .bind(admin.id)
    .bind(now_ms())
    .execute(&state.db)
    .await?
    .last_insert_id() as i64;
    Ok((StatusCode::CREATED, Json(json!({ "webhook": hook_json(&get_hook(&state, id).await?) }))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateHook {
    name: Option<String>,
    room_id: Option<i64>,
    url: Option<String>,
    trigger_words: Option<String>,
    enabled: Option<bool>,
    /// Nouveau jeton (entrant) ou nouveau secret (sortant).
    #[serde(default)]
    regenerate: bool,
}

/// PATCH /api/admin/webhooks/{id}
pub async fn update(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateHook = parse(&body)?;
    let hook = get_hook(&state, id).await?;
    if let Some(name) = &input.name {
        let name = trimmed(name, 80, "Nom")?;
        if name.is_empty() {
            fail!(bad_request, "Nom vide");
        }
        sqlx::query("UPDATE webhooks SET name = ? WHERE id = ?").bind(name).bind(id).execute(&state.db).await?;
    }
    if let Some(room_id) = input.room_id {
        check_room(&state, room_id).await?;
        sqlx::query("UPDATE webhooks SET room_id = ? WHERE id = ?").bind(room_id).bind(id).execute(&state.db).await?;
    }
    if let Some(url) = &input.url {
        if hook.kind == "out" {
            sqlx::query("UPDATE webhooks SET url = ? WHERE id = ?").bind(check_url(url)?).bind(id).execute(&state.db).await?;
        }
    }
    if let Some(words) = &input.trigger_words {
        let words = trimmed(words, 255, "Mots déclencheurs")?;
        sqlx::query("UPDATE webhooks SET trigger_words = ? WHERE id = ?").bind(words).bind(id).execute(&state.db).await?;
    }
    if let Some(enabled) = input.enabled {
        sqlx::query("UPDATE webhooks SET enabled = ? WHERE id = ?").bind(enabled).bind(id).execute(&state.db).await?;
    }
    if input.regenerate {
        sqlx::query("UPDATE webhooks SET token = ? WHERE id = ?").bind(new_token()).bind(id).execute(&state.db).await?;
    }
    Ok(Json(json!({ "webhook": hook_json(&get_hook(&state, id).await?) })))
}

/// DELETE /api/admin/webhooks/{id} (les messages déjà publiés restent, avec leur nom).
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    get_hook(&state, id).await?;
    sqlx::query("DELETE FROM webhooks WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(ok())
}

/// POST /api/admin/webhooks/{id}/test : envoie un message d'essai à un webhook sortant.
pub async fn test(State(state): State<AppState>, AdminUser(admin): AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let hook = get_hook(&state, id).await?;
    if hook.kind != "out" {
        fail!(bad_request, "Seul un webhook sortant peut être testé ainsi");
    }
    let message = json!({
        "id": 0, "roomId": hook.room_id, "parentId": null, "createdAt": now_ms(), "attachments": [],
        "body": "Message d'essai envoyé depuis l'administration de Causerie",
        "user": { "id": admin.id, "username": admin.username, "displayName": admin.display_name },
    });
    let payload = payload(&state, id, &hook.name, hook.room_id, &hook.room_name, &message, None);
    let status = deliver(&state, id, &hook.name, &hook.token, &hook.url, &payload, None).await;
    Ok(Json(json!({ "status": status })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_rfc4231() {
        // RFC 4231, cas de test n° 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(hex::encode(mac), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn mots_declencheurs() {
        assert_eq!(trigger_word("", "bonjour"), Some(None));
        assert_eq!(trigger_word("!meteo, !aide", "!METEO Paris"), Some(Some("!meteo".into())));
        assert_eq!(trigger_word("!meteo", "la !meteo"), None);
    }
}
