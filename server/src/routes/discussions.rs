//! Discussions : sous-conversations rattachées à un canal (ou à un message direct), avec leurs
//! propres membres. Une carte dans le salon d'origine les annonce ; lancée depuis un message,
//! la carte cite ce message.
//!
//! Une discussion d'un canal public est publique : les membres du canal peuvent la rejoindre.
//! Sinon elle est privée. Pas de discussion dans une discussion.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    add_member, parse,
    publish::{publish, Author, Post},
    push_room_state, require_member, trimmed,
};
use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    fail,
    model::{get_message, hydrate_message, room_for_user},
    realtime::send_to_room,
    state::{now_ms, AppState},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDiscussion {
    #[serde(default)]
    title: String,
    #[serde(default)]
    member_ids: Vec<i64>,
    /// Message d'où part la discussion (cité dans la carte).
    message_id: Option<i64>,
    /// Premier message, publié dans la discussion.
    #[serde(default)]
    text: String,
}

/// POST /api/rooms/{id}/discussions
pub async fn create(State(state): State<AppState>, user: AuthUser, Path(parent_id): Path<i64>, body: Bytes) -> AppResult<Response> {
    let input: NewDiscussion = parse(&body)?;
    if user.is_guest() {
        fail!(forbidden, "Action réservée aux membres (pas aux invités)");
    }
    super::roles::require(&user, "create-discussion")?;
    let (parent, _) = require_member(&state, parent_id, user.id).await?;
    if parent.parent_id.is_some() {
        fail!(bad_request, "Pas de discussion dans une discussion");
    }
    if parent.archived {
        fail!(forbidden, "Ce canal est archivé");
    }
    let title = trimmed(&input.title, 80, "Nom")?;
    if title.is_empty() {
        fail!(bad_request, "Donnez un nom à la discussion");
    }
    let origin = match input.message_id {
        Some(mid) => {
            let Some(m) = get_message(&state, mid).await?.filter(|m| m.room_id == parent_id) else {
                fail!(not_found, "Message introuvable")
            };
            Some(m.id)
        }
        None => None,
    };
    let kind = if parent.kind == "public" { "public" } else { "private" };
    let mut raw = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut raw);
    let name = format!("discussion-{}", hex::encode(raw));

    let mut tx = state.db.begin().await?;
    let room_id = sqlx::query(
        "INSERT INTO rooms (type, name, title, topic, created_by, created_at, parent_id) VALUES (?, ?, ?, '', ?, ?, ?)",
    )
    .bind(kind)
    .bind(&name)
    .bind(&title)
    .bind(user.id)
    .bind(now_ms())
    .bind(parent_id)
    .execute(&mut *tx)
    .await?
    .last_insert_id() as i64;
    add_member(&mut tx, room_id, user.id, "owner").await?;
    // Invités : seulement des membres du salon d'origine.
    for uid in input.member_ids.iter().take(500) {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM room_members m JOIN users u ON u.id = m.user_id
             WHERE m.room_id = ? AND m.user_id = ? AND u.disabled = FALSE)",
        )
        .bind(parent_id)
        .bind(uid)
        .fetch_one(&mut *tx)
        .await?;
        if ok {
            add_member(&mut tx, room_id, *uid, "member").await?;
        }
    }
    tx.commit().await?;
    push_room_state(&state, room_id, None).await;

    // Carte dans le salon d'origine.
    let card = publish(
        &state,
        Post {
            room_id: parent_id,
            parent_id: None,
            text: &format!("a lancé une discussion : {title}"),
            attachment_ids: &[],
            quoted_id: origin,
            poll: None,
            author: Author::User(user.id),
        },
    )
    .await?;
    if let Some(card_id) = card["id"].as_i64() {
        sqlx::query("UPDATE messages SET discussion_id = ? WHERE id = ?").bind(room_id).bind(card_id).execute(&state.db).await?;
        if let Some(m) = hydrate_message(&state, card_id).await? {
            send_to_room(&state, parent_id, &json!({ "type": "message.updated", "message": m }), None).await;
        }
    }
    // Premier message.
    let text = input.text.trim();
    if !text.is_empty() {
        publish(&state, Post::text(room_id, None, text, Author::User(user.id))).await?;
    }
    let view = room_for_user(&state, room_id, user.id).await?.ok_or_else(|| AppError::internal("discussion introuvable"))?;
    Ok((StatusCode::CREATED, Json(json!({ "room": view }))).into_response())
}

/// GET /api/rooms/{id}/discussions : discussions du salon que l'on peut voir.
pub async fn list(State(state): State<AppState>, user: AuthUser, Path(parent_id): Path<i64>) -> AppResult<Json<Value>> {
    require_member(&state, parent_id, user.id).await?;
    let rows: Vec<(i64, Option<String>, String, bool, i64, Option<i64>, i64, bool, Option<String>)> = sqlx::query_as(
        "SELECT r.id, r.title, r.type, r.archived,
                (SELECT COUNT(*) FROM messages m WHERE m.room_id = r.id),
                (SELECT MAX(m.created_at) FROM messages m WHERE m.room_id = r.id),
                (SELECT COUNT(*) FROM room_members m WHERE m.room_id = r.id),
                EXISTS(SELECT 1 FROM room_members m WHERE m.room_id = r.id AND m.user_id = ?),
                (SELECT u.display_name FROM users u WHERE u.id = r.created_by)
         FROM rooms r WHERE r.parent_id = ? ORDER BY r.created_at DESC",
    )
    .bind(user.id)
    .bind(parent_id)
    .fetch_all(&state.db)
    .await?;
    let list: Vec<Value> = rows
        .into_iter()
        .filter(|r| r.7 || (r.2 == "public" && !user.is_guest()))
        .map(|(id, title, kind, archived, count, last, members, joined, author)| {
            json!({ "id": id, "name": title, "type": kind, "archived": archived, "messageCount": count,
                    "lastAt": last, "memberCount": members, "joined": joined, "createdBy": author })
        })
        .collect();
    Ok(Json(json!({ "discussions": list })))
}
