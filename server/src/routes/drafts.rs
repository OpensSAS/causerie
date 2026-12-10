//! Brouillons synchronisés : ce qu'on a commencé à écrire suit d'un appareil à l'autre.

use axum::{body::Bytes, extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{ok, parse, require_member};
use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    state::{now_ms, AppState},
};

const MAX_DRAFT_CHARS: usize = 20_000;

/// GET /api/drafts : tous les brouillons de l'utilisateur, dans les salons dont il est membre.
pub async fn list(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let rows: Vec<(i64, i64, String, i64)> = sqlx::query_as(
        "SELECT d.room_id, d.parent_id, d.body, d.updated_at FROM drafts d
         JOIN room_members rm ON rm.room_id = d.room_id AND rm.user_id = d.user_id
         WHERE d.user_id = ?",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let drafts: Vec<Value> = rows
        .into_iter()
        .map(|(room, parent, body, at)| {
            json!({ "roomId": room, "parentId": if parent == 0 { None } else { Some(parent) }, "body": body, "updatedAt": at })
        })
        .collect();
    Ok(Json(json!({ "drafts": drafts })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftInput {
    room_id: i64,
    parent_id: Option<i64>,
    body: String,
    /// Identifiant de la fenêtre qui écrit : elle ignore son propre écho.
    client_id: Option<String>,
}

/// PUT /api/drafts : enregistre (ou efface, si le texte est vide) un brouillon.
pub async fn save(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: DraftInput = parse(&body)?;
    require_member(&state, input.room_id, user.id).await?;
    if input.body.chars().count() > MAX_DRAFT_CHARS {
        fail!(bad_request, "Brouillon trop long");
    }
    let parent = input.parent_id.unwrap_or(0);
    let now = now_ms();
    if input.body.trim().is_empty() {
        sqlx::query("DELETE FROM drafts WHERE user_id = ? AND room_id = ? AND parent_id = ?")
            .bind(user.id)
            .bind(input.room_id)
            .bind(parent)
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO drafts (user_id, room_id, parent_id, body, updated_at) VALUES (?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE body = VALUES(body), updated_at = VALUES(updated_at)",
        )
        .bind(user.id)
        .bind(input.room_id)
        .bind(parent)
        .bind(&input.body)
        .bind(now)
        .execute(&state.db)
        .await?;
    }
    let body = if input.body.trim().is_empty() { "" } else { input.body.as_str() };
    notify(&state, user.id, input.room_id, input.parent_id, body, input.client_id.as_deref()).await;
    Ok(ok())
}

/// Efface le brouillon une fois le message envoyé (depuis n'importe quel appareil).
pub async fn clear(state: &AppState, user_id: i64, room_id: i64, parent_id: Option<i64>) {
    let done = sqlx::query("DELETE FROM drafts WHERE user_id = ? AND room_id = ? AND parent_id = ?")
        .bind(user_id)
        .bind(room_id)
        .bind(parent_id.unwrap_or(0))
        .execute(&state.db)
        .await
        .map(|r| r.rows_affected())
        .unwrap_or(0);
    if done > 0 {
        notify(state, user_id, room_id, parent_id, "", None).await;
    }
}

async fn notify(state: &AppState, user_id: i64, room_id: i64, parent_id: Option<i64>, body: &str, client_id: Option<&str>) {
    state
        .hub
        .send_to_user(
            user_id,
            &json!({ "type": "draft.updated", "roomId": room_id, "parentId": parent_id, "body": body, "clientId": client_id }),
        )
        .await;
}
