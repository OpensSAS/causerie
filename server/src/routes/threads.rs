//! Fils suivis : liste, non-lus, suivre / ne plus suivre, marquer lu.
//!
//! On suit un fil quand on en a écrit le message d'origine, qu'on y répond ou qu'on y est mentionné.
//! Les non-lus d'un fil sont les réponses des autres postérieures à la dernière réponse lue.

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{ok, parse, require_member};
use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    model::{get_message, hydrate_messages, MessageRow, MESSAGE_COLS},
    state::{now_ms, AppState},
};

#[derive(sqlx::FromRow)]
struct FollowRow {
    message_id: i64,
    last_read_id: i64,
    unread: i64,
    mentions: i64,
    last_reply_id: Option<i64>,
}

/// Fils suivis par l'utilisateur (tous, ou un seul), limités aux salons dont il est membre.
async fn follow_rows(state: &AppState, user_id: i64, only: Option<i64>) -> AppResult<Vec<FollowRow>> {
    let filter = if only.is_some() { "AND tf.message_id = ?" } else { "" };
    let sql = format!(
        "SELECT tf.message_id, tf.last_read_id,
           (SELECT COUNT(*) FROM messages r WHERE r.parent_id = tf.message_id AND r.id > tf.last_read_id
              AND (r.user_id IS NULL OR r.user_id <> tf.user_id)) AS unread,
           (SELECT COUNT(*) FROM mentions mn JOIN messages r ON r.id = mn.message_id
              WHERE r.parent_id = tf.message_id AND mn.user_id = tf.user_id AND r.id > tf.last_read_id) AS mentions,
           (SELECT MAX(r.id) FROM messages r WHERE r.parent_id = tf.message_id) AS last_reply_id
         FROM thread_follows tf
         JOIN messages m ON m.id = tf.message_id
         JOIN room_members rm ON rm.room_id = m.room_id AND rm.user_id = tf.user_id
         WHERE tf.user_id = ? AND tf.following {filter}
         HAVING last_reply_id IS NOT NULL
         ORDER BY last_reply_id DESC
         LIMIT 200"
    );
    let mut q = sqlx::query_as(&sql).bind(user_id);
    if let Some(id) = only {
        q = q.bind(id);
    }
    Ok(q.fetch_all(&state.db).await?)
}

async fn summaries(state: &AppState, rows: Vec<FollowRow>) -> AppResult<Vec<Value>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.message_id).collect();
    let sql = format!("SELECT {MESSAGE_COLS} FROM messages WHERE id IN ({})", crate::model::placeholders(ids.len()));
    let mut q = sqlx::query_as::<_, MessageRow>(&sql);
    for id in &ids {
        q = q.bind(id);
    }
    let roots = hydrate_messages(state, &q.fetch_all(&state.db).await?).await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let root = roots.iter().find(|m| m["id"] == r.message_id)?.clone();
            Some(json!({
                "rootId": r.message_id,
                "roomId": root["roomId"],
                "lastReadId": r.last_read_id,
                "lastReplyId": r.last_reply_id,
                "unread": r.unread,
                "mentions": r.mentions,
                "root": root,
            }))
        })
        .collect())
}

/// Résumé d'un fil pour un utilisateur, ou `None` s'il ne le suit pas.
pub async fn summary(state: &AppState, root_id: i64, user_id: i64) -> AppResult<Option<Value>> {
    let rows = follow_rows(state, user_id, Some(root_id)).await?;
    Ok(summaries(state, rows).await?.pop())
}

/// Envoie à l'utilisateur l'état à jour d'un fil (suivi ou non).
pub async fn push_thread_state(state: &AppState, root_id: i64, user_id: i64) {
    match summary(state, root_id, user_id).await {
        Ok(Some(thread)) => state.hub.send_to_user(user_id, &json!({ "type": "thread.updated", "thread": thread })).await,
        Ok(None) => state.hub.send_to_user(user_id, &json!({ "type": "thread.removed", "rootId": root_id })).await,
        Err(e) => tracing::warn!("état du fil {root_id} : {}", e.message),
    }
}

/// Après une réponse : abonne l'auteur du fil, celui qui répond et les personnes mentionnées,
/// puis prévient tous les abonnés.
/// `author` vaut None pour une réponse publiée par un webhook.
pub async fn after_reply(state: &AppState, root: &MessageRow, reply_id: i64, author: Option<i64>, mentioned: &[i64]) -> AppResult<()> {
    let now = now_ms();
    // Répondre, c'est suivre à nouveau, et avoir lu jusqu'à sa propre réponse.
    if let Some(author) = author {
    sqlx::query(
        "INSERT INTO thread_follows (message_id, user_id, last_read_id, following, created_at) VALUES (?, ?, ?, TRUE, ?)
         ON DUPLICATE KEY UPDATE following = TRUE, last_read_id = GREATEST(last_read_id, VALUES(last_read_id))",
    )
    .bind(root.id)
    .bind(author)
    .bind(reply_id)
    .bind(now)
    .execute(&state.db)
    .await?;
    }
    // Les autres : abonnés s'ils ne l'étaient pas déjà (un « ne plus suivre » est respecté).
    let others = root.user_id.into_iter().chain(mentioned.iter().copied()).filter(|id| Some(*id) != author);
    for uid in others {
        sqlx::query("INSERT IGNORE INTO thread_follows (message_id, user_id, last_read_id, created_at) VALUES (?, ?, 0, ?)")
            .bind(root.id)
            .bind(uid)
            .bind(now)
            .execute(&state.db)
            .await?;
    }
    notify_followers(state, root.id).await;
    Ok(())
}

/// Prévient chaque abonné du fil (nouvelle réponse, réponse supprimée...).
pub async fn notify_followers(state: &AppState, root_id: i64) {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT user_id FROM thread_follows WHERE message_id = ? AND following")
        .bind(root_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    for uid in ids {
        push_thread_state(state, root_id, uid).await;
    }
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let rows = follow_rows(&state, user.id, None).await?;
    Ok(Json(json!({ "threads": summaries(&state, rows).await? })))
}

async fn root_for(state: &AppState, id: i64, user_id: i64) -> AppResult<MessageRow> {
    let root = get_message(state, id).await?.filter(|m| m.parent_id.is_none());
    let Some(root) = root else { fail!(not_found, "Fil introuvable") };
    require_member(state, root.room_id, user_id).await?;
    Ok(root)
}

pub async fn follow(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let root = root_for(&state, id, user.id).await?;
    // Suivre un fil sans en recevoir tout l'historique comme non lu.
    sqlx::query(
        "INSERT INTO thread_follows (message_id, user_id, last_read_id, following, created_at)
         VALUES (?, ?, (SELECT COALESCE(MAX(id), 0) FROM messages WHERE parent_id = ?), TRUE, ?)
         ON DUPLICATE KEY UPDATE following = TRUE",
    )
    .bind(root.id)
    .bind(user.id)
    .bind(root.id)
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    push_thread_state(&state, root.id, user.id).await;
    Ok(ok())
}

pub async fn unfollow(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let root = root_for(&state, id, user.id).await?;
    sqlx::query(
        "INSERT INTO thread_follows (message_id, user_id, last_read_id, following, created_at) VALUES (?, ?, 0, FALSE, ?)
         ON DUPLICATE KEY UPDATE following = FALSE",
    )
    .bind(root.id)
    .bind(user.id)
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    push_thread_state(&state, root.id, user.id).await;
    Ok(ok())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadInput {
    up_to: Option<i64>,
}

pub async fn read(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: ReadInput = parse(&body)?;
    let root = root_for(&state, id, user.id).await?;
    let latest: Option<i64> = sqlx::query_scalar("SELECT MAX(id) FROM messages WHERE parent_id = ?")
        .bind(root.id)
        .fetch_one(&state.db)
        .await?;
    let latest = latest.unwrap_or(0);
    let up_to = input.up_to.map_or(latest, |u| u.min(latest));
    sqlx::query("UPDATE thread_follows SET last_read_id = GREATEST(last_read_id, ?) WHERE message_id = ? AND user_id = ?")
        .bind(up_to)
        .bind(root.id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    push_thread_state(&state, root.id, user.id).await;
    Ok(ok())
}
