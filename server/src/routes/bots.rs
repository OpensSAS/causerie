//! Bots : comptes techniques créés par un administrateur, sans mot de passe.
//! Ils utilisent toute l'API (et le temps réel /ws) avec un jeton :
//! `Authorization: Bearer cbot_...`. Le jeton n'est montré qu'une fois ; on peut en
//! générer un nouveau (l'ancien cesse alors de fonctionner).
//!
//! Un bot doit être membre d'un canal pour y lire et y écrire (on l'ajoute comme une personne).
//! Ses messages ne déclenchent pas les webhooks sortants (pas de boucle).

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{add_member, parse, trimmed, USERNAME_RE};
use crate::{
    auth::{new_token, sha256_hex, AdminUser, BOT_TOKEN_PREFIX},
    error::{AppError, AppResult},
    fail,
    model::{get_user, public_user},
    state::{now_ms, AppState},
};

async fn bot_json(state: &AppState, id: i64) -> AppResult<Value> {
    let u = get_user(state, id).await?.filter(|u| u.bot).ok_or_else(|| AppError::not_found("Bot introuvable"))?;
    let mut v = public_user(state, &u).await;
    v["disabled"] = json!(u.disabled);
    v["createdAt"] = json!(u.created_at);
    let token: Option<(i64, Option<i64>)> = sqlx::query_as("SELECT created_at, last_used FROM bot_tokens WHERE user_id = ? ORDER BY created_at DESC LIMIT 1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    v["tokenCreatedAt"] = json!(token.map(|t| t.0));
    v["lastUsedAt"] = json!(token.and_then(|t| t.1));
    let rooms: Vec<String> = sqlx::query_scalar(
        "SELECT r.name FROM room_members rm JOIN rooms r ON r.id = rm.room_id WHERE rm.user_id = ? AND r.type <> 'dm' ORDER BY r.name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    v["rooms"] = json!(rooms);
    Ok(v)
}

/// Remplace le jeton du bot et renvoie le nouveau (en clair, une seule fois).
async fn issue_token(state: &AppState, user_id: i64) -> AppResult<String> {
    let token = format!("{BOT_TOKEN_PREFIX}{}", new_token());
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM bot_tokens WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO bot_tokens (token_hash, user_id, created_at) VALUES (?, ?, ?)")
        .bind(sha256_hex(&token))
        .bind(user_id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(token)
}

/// GET /api/admin/bots
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE bot ORDER BY username").fetch_all(&state.db).await?;
    let mut bots = Vec::new();
    for id in ids {
        bots.push(bot_json(&state, id).await?);
    }
    Ok(Json(json!({ "bots": bots })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBot {
    #[serde(default)]
    username: String,
    #[serde(default)]
    display_name: String,
    /// Canaux rejoints tout de suite.
    #[serde(default)]
    room_ids: Vec<i64>,
}

/// POST /api/admin/bots : crée le bot et renvoie son jeton.
pub async fn create(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Response> {
    let input: NewBot = parse(&body)?;
    let username = input.username.trim();
    if !USERNAME_RE.is_match(username) {
        fail!(bad_request, "Identifiant invalide (2 à 32 caractères : lettres, chiffres, . _ -)");
    }
    let display = trimmed(&input.display_name, 64, "Nom affiché")?;
    let display = if display.is_empty() { username.to_string() } else { display };
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?").bind(username).fetch_optional(&state.db).await?;
    if exists.is_some() {
        fail!(conflict, "Cet identifiant est déjà pris");
    }
    let mut tx = state.db.begin().await?;
    // « ! » n'est jamais un hachage valide : aucune connexion par mot de passe.
    let id = sqlx::query(
        "INSERT INTO users (username, display_name, password_hash, role, created_at, bot) VALUES (?, ?, '!bot', 'user', ?, TRUE)",
    )
    .bind(username)
    .bind(&display)
    .bind(now_ms())
    .execute(&mut *tx)
    .await?
    .last_insert_id() as i64;
    for rid in input.room_ids.iter().take(50) {
        let ok_room: Option<i64> =
            sqlx::query_scalar("SELECT id FROM rooms WHERE id = ? AND type <> 'dm'").bind(rid).fetch_optional(&mut *tx).await?;
        if ok_room.is_some() {
            add_member(&mut tx, *rid, id, "member").await?;
        }
    }
    tx.commit().await?;
    let token = issue_token(&state, id).await?;
    let bot = bot_json(&state, id).await?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": bot })).await;
    for rid in input.room_ids.iter().take(50) {
        super::push_room_state(&state, *rid, None).await;
    }
    Ok((StatusCode::CREATED, Json(json!({ "bot": bot, "token": token }))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBot {
    display_name: Option<String>,
    disabled: Option<bool>,
}

/// PATCH /api/admin/bots/{id}
pub async fn update(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateBot = parse(&body)?;
    bot_json(&state, id).await?;
    if let Some(name) = &input.display_name {
        let name = trimmed(name, 64, "Nom affiché")?;
        if name.is_empty() {
            fail!(bad_request, "Nom affiché vide");
        }
        sqlx::query("UPDATE users SET display_name = ? WHERE id = ?").bind(name).bind(id).execute(&state.db).await?;
    }
    if let Some(d) = input.disabled {
        sqlx::query("UPDATE users SET disabled = ? WHERE id = ?").bind(d).bind(id).execute(&state.db).await?;
        if d {
            // Coupe ses connexions temps réel ouvertes.
            state.hub.disconnect_user(id).await;
        }
    }
    let bot = bot_json(&state, id).await?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": bot })).await;
    Ok(Json(json!({ "bot": bot })))
}

/// POST /api/admin/bots/{id}/token : nouveau jeton (l'ancien ne marche plus).
pub async fn new_token_route(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    bot_json(&state, id).await?;
    let token = issue_token(&state, id).await?;
    state.hub.disconnect_user(id).await;
    Ok(Json(json!({ "bot": bot_json(&state, id).await?, "token": token })))
}
