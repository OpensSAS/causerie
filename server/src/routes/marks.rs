//! Lien vers un message, épingles d'un salon et messages mis de côté.

use axum::{
    extract::{Path, State},
    Json,
};
use serde_json::{json, Value};

use super::{can_moderate, ok, require_member};
use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    model::{get_message, hydrate_message, hydrate_messages, MessageRow, MESSAGE_COLS_M},
    realtime::send_to_room,
    state::{now_ms, AppState},
};

/// GET /api/messages/{id} : ouvrir un lien vers un message.
pub async fn get(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Message introuvable") };
    require_member(&state, msg.room_id, user.id).await?;
    Ok(Json(json!({ "message": hydrate_message(&state, id).await? })))
}

/// Épingler : propriétaire, modérateurs et admins dans un canal ; tout participant d'un message direct.
async fn set_pin(state: &AppState, user: &AuthUser, id: i64, pin: bool) -> AppResult<Json<Value>> {
    let Some(msg) = get_message(state, id).await? else { fail!(not_found, "Message introuvable") };
    let (room, member) = require_member(state, msg.room_id, user.id).await?;
    if room.kind != "dm" && !can_moderate(user, &room, &member) {
        fail!(forbidden, "Seuls le propriétaire et les modérateurs épinglent des messages");
    }
    if msg.parent_id.is_some() {
        fail!(bad_request, "Seuls les messages principaux peuvent être épinglés");
    }
    let (at, by) = if pin { (Some(now_ms()), Some(user.id)) } else { (None, None) };
    sqlx::query("UPDATE messages SET pinned_at = ?, pinned_by = ? WHERE id = ?")
        .bind(at)
        .bind(by)
        .bind(id)
        .execute(&state.db)
        .await?;
    let message = hydrate_message(state, id).await?;
    send_to_room(state, msg.room_id, &json!({ "type": "message.updated", "message": message }), None).await;
    Ok(Json(json!({ "message": message })))
}

pub async fn pin(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    set_pin(&state, &user, id, true).await
}

pub async fn unpin(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    set_pin(&state, &user, id, false).await
}

/// GET /api/rooms/{id}/pinned
pub async fn pinned(State(state): State<AppState>, user: AuthUser, Path(room_id): Path<i64>) -> AppResult<Json<Value>> {
    require_member(&state, room_id, user.id).await?;
    let rows: Vec<MessageRow> = sqlx::query_as(&format!(
        "SELECT {MESSAGE_COLS_M} FROM messages m WHERE m.room_id = ? AND m.pinned_at IS NOT NULL ORDER BY m.pinned_at DESC LIMIT 200"
    ))
    .bind(room_id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "messages": hydrate_messages(&state, &rows).await? })))
}

async fn set_saved(state: &AppState, user: &AuthUser, id: i64, save: bool) -> AppResult<Json<Value>> {
    let Some(msg) = get_message(state, id).await? else { fail!(not_found, "Message introuvable") };
    require_member(state, msg.room_id, user.id).await?;
    if save {
        sqlx::query("INSERT IGNORE INTO saved_messages (user_id, message_id, created_at) VALUES (?, ?, ?)")
            .bind(user.id)
            .bind(id)
            .bind(now_ms())
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query("DELETE FROM saved_messages WHERE user_id = ? AND message_id = ?")
            .bind(user.id)
            .bind(id)
            .execute(&state.db)
            .await?;
    }
    // Les autres fenêtres de la même personne se mettent à jour.
    state.hub.send_to_user(user.id, &json!({ "type": "saved.changed", "messageId": id, "saved": save })).await;
    Ok(ok())
}

pub async fn save(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    set_saved(&state, &user, id, true).await
}

pub async fn unsave(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    set_saved(&state, &user, id, false).await
}

/// GET /api/saved : messages mis de côté, des salons dont on est encore membre.
pub async fn saved(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let rows: Vec<MessageRow> = sqlx::query_as(&format!(
        "SELECT {MESSAGE_COLS_M} FROM saved_messages s
         JOIN messages m ON m.id = s.message_id
         JOIN room_members rm ON rm.room_id = m.room_id AND rm.user_id = s.user_id
         WHERE s.user_id = ? ORDER BY s.created_at DESC LIMIT 500"
    ))
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({ "messages": hydrate_messages(&state, &rows).await? })))
}
