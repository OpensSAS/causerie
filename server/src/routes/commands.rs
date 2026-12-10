//! Commandes « / », créées par les administrateurs.
//!
//! Quand quelqu'un tape `/meteo Paris`, Causerie envoie à l'adresse de la commande un JSON
//! signé (en-tête `X-Causerie-Signature: sha256=<hmac>`, comme les webhooks sortants) :
//! `{"command": "/meteo", "text": "Paris", "user": {...}, "room": {...}, "parentId": null}`.
//!
//! Le service répond `{"text": "...", "visibility": "public" | "private", "username": "..."}` :
//! - `public` : la réponse est publiée dans le canal (ou le fil), visible de tous ;
//! - `private` (par défaut) : seule la personne qui a tapé la commande la voit.
//!
//! Les valeurs de Slack sont aussi comprises : `response_type: "in_channel" | "ephemeral"`.

use std::sync::LazyLock;

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    check_can_post, ok, parse,
    publish::{publish, Author, Post},
    require_member, trimmed,
    webhooks::{hmac_sha256, CLIENT},
};
use crate::{
    auth::{new_token, AdminUser, AuthUser},
    error::{AppError, AppResult},
    fail,
    state::{now_ms, AppState},
};

const MAX_RESPONSE_BYTES: usize = 64 * 1024;

static NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,31}$").unwrap());

#[derive(sqlx::FromRow)]
struct CommandRow {
    id: i64,
    name: String,
    description: String,
    usage_hint: String,
    url: String,
    secret: String,
    display_name: String,
    enabled: bool,
    created_at: i64,
    last_at: Option<i64>,
    last_status: String,
}

const COLS: &str = "id, name, description, usage_hint, url, secret, display_name, enabled, created_at, last_at, last_status";

fn admin_json(r: &CommandRow) -> Value {
    json!({
        "id": r.id,
        "name": r.name,
        "description": r.description,
        "usageHint": r.usage_hint,
        "url": r.url,
        "secret": r.secret,
        "displayName": r.display_name,
        "enabled": r.enabled,
        "createdAt": r.created_at,
        "lastAt": r.last_at,
        "lastStatus": r.last_status,
    })
}

async fn by_id(state: &AppState, id: i64) -> AppResult<CommandRow> {
    sqlx::query_as(&format!("SELECT {COLS} FROM slash_commands WHERE id = ?"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Commande introuvable"))
}

async fn record(state: &AppState, id: i64, status: &str) {
    let status: String = status.chars().take(250).collect();
    let _ = sqlx::query("UPDATE slash_commands SET last_at = ?, last_status = ? WHERE id = ?")
        .bind(now_ms())
        .bind(status)
        .bind(id)
        .execute(&state.db)
        .await;
}

/// GET /api/commands : commandes proposées dans la zone de saisie.
pub async fn list(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Value>> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT name, description, usage_hint FROM slash_commands WHERE enabled ORDER BY name")
            .fetch_all(&state.db)
            .await?;
    let commands: Vec<Value> =
        rows.into_iter().map(|(n, d, u)| json!({ "name": n, "description": d, "usageHint": u })).collect();
    Ok(Json(json!({ "commands": commands })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    room_id: i64,
    parent_id: Option<i64>,
    #[serde(default)]
    text: String,
}

/// Sépare « /meteo Paris » en (« meteo », « Paris »).
fn split_command(text: &str) -> Option<(String, String)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let (name, args) = match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim()),
        None => (rest, ""),
    };
    let name = name.to_lowercase();
    NAME_RE.is_match(&name).then(|| (name, args.to_string()))
}

/// POST /api/commands/run
pub async fn run(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: Run = parse(&body)?;
    let (room, member) = require_member(&state, input.room_id, user.id).await?;
    let Some((name, args)) = split_command(&input.text) else { fail!(bad_request, "Commande invalide") };
    let cmd: Option<CommandRow> = sqlx::query_as(&format!("SELECT {COLS} FROM slash_commands WHERE name = ? AND enabled"))
        .bind(&name)
        .fetch_optional(&state.db)
        .await?;
    let Some(cmd) = cmd else { fail!(not_found, "Commande inconnue : /{}", name) };
    if args.chars().count() > 2000 {
        fail!(bad_request, "Texte trop long");
    }

    let payload = json!({
        "command": format!("/{name}"),
        "text": args,
        "user": { "id": user.id, "username": user.username, "displayName": user.display_name },
        "room": { "id": room.id, "name": room.name, "type": room.kind },
        "parentId": input.parent_id,
        "createdAt": now_ms(),
    });
    let raw = payload.to_string();
    let signature = hex::encode(hmac_sha256(cmd.secret.as_bytes(), raw.as_bytes()));
    let sent = CLIENT
        .post(&cmd.url)
        .header("content-type", "application/json")
        .header("x-causerie-event", "command")
        .header("x-causerie-signature", format!("sha256={signature}"))
        .body(raw)
        .send()
        .await;
    let mut resp = match sent {
        Ok(r) => r,
        Err(e) => {
            let why = if e.is_timeout() { "délai dépassé".to_string() } else { e.to_string() };
            record(&state, cmd.id, &format!("Échec : {why}")).await;
            fail!(bad_gateway, "Le service de /{} ne répond pas", name);
        }
    };
    let code = resp.status();
    record(&state, cmd.id, format!("{} {}", code.as_u16(), code.canonical_reason().unwrap_or("")).trim()).await;
    if !code.is_success() {
        fail!(bad_gateway, "Le service de /{} a répondu une erreur ({})", name, code.as_u16());
    }
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if buf.len() + chunk.len() > MAX_RESPONSE_BYTES {
            fail!(bad_gateway, "Réponse trop longue");
        }
        buf.extend_from_slice(&chunk);
    }
    // Réponse vide ou en texte brut : rien à publier, ou un texte privé.
    let answer: Value = serde_json::from_slice(&buf).unwrap_or_else(|_| {
        let text = String::from_utf8_lossy(&buf).trim().to_string();
        if text.is_empty() { Value::Null } else { json!({ "text": text }) }
    });
    let Some(text) = answer["text"].as_str().map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(Json(json!({ "ok": true })));
    };
    let public = matches!(answer["visibility"].as_str(), Some("public"))
        || matches!(answer["response_type"].as_str(), Some("in_channel"));
    let display: String = answer["username"]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(&cmd.display_name)
        .chars()
        .take(80)
        .collect();
    if public {
        check_can_post(&user, &room, &member, input.parent_id.is_some())?;
        let message =
            publish(&state, Post::text(room.id, input.parent_id, text, Author::Named { webhook_id: None, name: &display })).await?;
        return Ok(Json(json!({ "message": message })));
    }
    Ok(Json(json!({ "ephemeral": { "text": text.chars().take(10_000).collect::<String>(), "name": display, "command": format!("/{name}") } })))
}

/* Administration ------------------------------------------------------------- */

/// GET /api/admin/commands
pub async fn admin_list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let rows: Vec<CommandRow> = sqlx::query_as(&format!("SELECT {COLS} FROM slash_commands ORDER BY name")).fetch_all(&state.db).await?;
    Ok(Json(json!({ "commands": rows.iter().map(admin_json).collect::<Vec<_>>() })))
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

fn check_name(name: &str) -> AppResult<String> {
    let n = name.trim().trim_start_matches('/').to_lowercase();
    if !NAME_RE.is_match(&n) {
        fail!(bad_request, "Nom invalide : lettres minuscules, chiffres, - et _ (32 au plus)");
    }
    Ok(n)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCommand {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    usage_hint: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    display_name: String,
}

/// POST /api/admin/commands
pub async fn create(State(state): State<AppState>, AdminUser(admin): AdminUser, body: Bytes) -> AppResult<Response> {
    let input: NewCommand = parse(&body)?;
    let name = check_name(&input.name)?;
    let url = check_url(&input.url)?;
    let description = trimmed(&input.description, 200, "Description")?;
    let hint = trimmed(&input.usage_hint, 100, "Aide")?;
    let display = trimmed(&input.display_name, 80, "Nom affiché")?;
    let display = if display.is_empty() { format!("/{name}") } else { display };
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM slash_commands WHERE name = ?").bind(&name).fetch_optional(&state.db).await?;
    if exists.is_some() {
        fail!(conflict, "La commande /{} existe déjà", name);
    }
    let id = sqlx::query(
        "INSERT INTO slash_commands (name, description, usage_hint, url, secret, display_name, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(description)
    .bind(hint)
    .bind(url)
    .bind(new_token())
    .bind(display)
    .bind(admin.id)
    .bind(now_ms())
    .execute(&state.db)
    .await?
    .last_insert_id() as i64;
    state.hub.broadcast(&json!({ "type": "commands.changed" })).await;
    Ok((StatusCode::CREATED, Json(json!({ "command": admin_json(&by_id(&state, id).await?) }))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCommand {
    description: Option<String>,
    usage_hint: Option<String>,
    url: Option<String>,
    display_name: Option<String>,
    enabled: Option<bool>,
    #[serde(default)]
    regenerate: bool,
}

/// PATCH /api/admin/commands/{id}
pub async fn update(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateCommand = parse(&body)?;
    by_id(&state, id).await?;
    if let Some(v) = &input.description {
        sqlx::query("UPDATE slash_commands SET description = ? WHERE id = ?").bind(trimmed(v, 200, "Description")?).bind(id).execute(&state.db).await?;
    }
    if let Some(v) = &input.usage_hint {
        sqlx::query("UPDATE slash_commands SET usage_hint = ? WHERE id = ?").bind(trimmed(v, 100, "Aide")?).bind(id).execute(&state.db).await?;
    }
    if let Some(v) = &input.url {
        sqlx::query("UPDATE slash_commands SET url = ? WHERE id = ?").bind(check_url(v)?).bind(id).execute(&state.db).await?;
    }
    if let Some(v) = &input.display_name {
        let v = trimmed(v, 80, "Nom affiché")?;
        if v.is_empty() {
            fail!(bad_request, "Nom affiché vide");
        }
        sqlx::query("UPDATE slash_commands SET display_name = ? WHERE id = ?").bind(v).bind(id).execute(&state.db).await?;
    }
    if let Some(v) = input.enabled {
        sqlx::query("UPDATE slash_commands SET enabled = ? WHERE id = ?").bind(v).bind(id).execute(&state.db).await?;
    }
    if input.regenerate {
        sqlx::query("UPDATE slash_commands SET secret = ? WHERE id = ?").bind(new_token()).bind(id).execute(&state.db).await?;
    }
    state.hub.broadcast(&json!({ "type": "commands.changed" })).await;
    Ok(Json(json!({ "command": admin_json(&by_id(&state, id).await?) })))
}

/// DELETE /api/admin/commands/{id}
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    by_id(&state, id).await?;
    sqlx::query("DELETE FROM slash_commands WHERE id = ?").bind(id).execute(&state.db).await?;
    state.hub.broadcast(&json!({ "type": "commands.changed" })).await;
    Ok(ok())
}

#[cfg(test)]
mod tests {
    use super::split_command;

    #[test]
    fn decoupe_commande() {
        assert_eq!(split_command("/meteo Paris  nord"), Some(("meteo".into(), "Paris  nord".into())));
        assert_eq!(split_command("/AIDE"), Some(("aide".into(), "".into())));
        assert_eq!(split_command("bonjour"), None);
        assert_eq!(split_command("/home/user"), None);
    }
}
