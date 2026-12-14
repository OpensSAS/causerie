//! Messages : historique, fils, envoi, modification, suppression, réactions, recherche.

use std::sync::LazyLock;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::MySqlConnection;

use super::{
    can_moderate, check_can_post, ok, parse,
    publish::{publish, Author, Post, MAX_BODY_CHARS},
    push_room_state, require_member, threads,
};
use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    model::{get_message, hydrate_message, hydrate_messages, MessageRow, MESSAGE_COLS, MESSAGE_COLS_M},
    realtime::send_to_room,
    routes::files::remove_stored_files,
    state::{now_ms, AppState},
};

static MENTION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[^\p{L}\p{N}_@])@([A-Za-z0-9._-]{2,32})").unwrap());

/// Membres du salon mentionnés dans le texte (@identifiant, @équipe, @all, @here, @tous).
async fn extract_mentions(conn: &mut MySqlConnection, body: &str, room_id: i64) -> AppResult<Vec<i64>> {
    let mut names: Vec<String> = Vec::new();
    let mut everyone = false;
    for cap in MENTION_RE.captures_iter(body) {
        let name = cap[1].trim_end_matches('.').to_lowercase();
        if matches!(name.as_str(), "all" | "here" | "tous") {
            everyone = true;
        } else {
            names.push(name);
        }
    }
    if !everyone && names.is_empty() {
        return Ok(vec![]);
    }
    let members: Vec<(i64, String)> = sqlx::query_as(
        "SELECT u.id, u.username FROM room_members rm JOIN users u ON u.id = rm.user_id WHERE rm.room_id = ?",
    )
    .bind(room_id)
    .fetch_all(&mut *conn)
    .await?;
    // Équipe mentionnée par son identifiant : ses membres présents dans le salon.
    let mut team_members: Vec<i64> = Vec::new();
    if !everyone && !names.is_empty() {
        let sql = format!(
            "SELECT DISTINCT gm.user_id FROM user_groups g JOIN group_members gm ON gm.group_id = g.id
             WHERE g.handle IN ({})",
            crate::model::placeholders(names.len())
        );
        let mut q = sqlx::query_scalar::<_, i64>(&sql).persistent(false);
        for name in &names {
            q = q.bind(name);
        }
        team_members = q.fetch_all(&mut *conn).await?;
    }
    Ok(members
        .into_iter()
        .filter(|(id, username)| everyone || names.contains(&username.to_lowercase()) || team_members.contains(id))
        .map(|(id, _)| id)
        .collect())
}

pub(super) async fn save_mentions(conn: &mut MySqlConnection, message_id: i64, author: i64, body: &str, room_id: i64) -> AppResult<Vec<i64>> {
    sqlx::query("DELETE FROM mentions WHERE message_id = ?").bind(message_id).execute(&mut *conn).await?;
    let ids: Vec<i64> = extract_mentions(conn, body, room_id).await?.into_iter().filter(|id| *id != author).collect();
    for uid in &ids {
        sqlx::query("INSERT IGNORE INTO mentions (message_id, user_id) VALUES (?, ?)")
            .bind(message_id)
            .bind(uid)
            .execute(&mut *conn)
            .await?;
    }
    Ok(ids)
}

#[derive(Deserialize)]
pub struct ListQuery {
    before: Option<i64>,
    after: Option<i64>,
    around: Option<i64>,
    limit: Option<i64>,
}

async fn top_level(state: &AppState, sql_where: &str, order: &str, room_id: i64, pivot: i64, limit: i64) -> AppResult<Vec<MessageRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {MESSAGE_COLS} FROM messages WHERE room_id = ? AND parent_id IS NULL AND {sql_where} ORDER BY id {order} LIMIT ?"
    ))
    .bind(room_id)
    .bind(pivot)
    .bind(limit)
    .fetch_all(&state.db)
    .await?)
}

pub async fn list(State(state): State<AppState>, user: AuthUser, Path(room_id): Path<i64>, Query(q): Query<ListQuery>) -> AppResult<Json<Value>> {
    require_member(&state, room_id, user.id).await?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);

    if let Some(around) = q.around {
        // Contexte autour d'un message (résultat de recherche).
        let mut before = top_level(&state, "id < ?", "DESC", room_id, around, 25).await?;
        let after = top_level(&state, "id >= ?", "ASC", room_id, around, 25).await?;
        let (has_more, has_newer) = (before.len() == 25, after.len() == 25);
        before.reverse();
        before.extend(after);
        let messages = hydrate_messages(&state, &before).await?;
        return Ok(Json(json!({ "messages": messages, "hasMore": has_more, "hasNewer": has_newer })));
    }
    if let Some(after) = q.after {
        if after < 0 {
            fail!(bad_request, "after invalide");
        }
        let rows = top_level(&state, "id > ?", "ASC", room_id, after, limit).await?;
        let has_newer = rows.len() as i64 == limit;
        let messages = hydrate_messages(&state, &rows).await?;
        return Ok(Json(json!({ "messages": messages, "hasMore": false, "hasNewer": has_newer })));
    }
    let mut rows = top_level(&state, "id < ?", "DESC", room_id, q.before.unwrap_or(i64::MAX), limit).await?;
    let has_more = rows.len() as i64 == limit;
    rows.reverse();
    let messages = hydrate_messages(&state, &rows).await?;
    Ok(Json(json!({ "messages": messages, "hasMore": has_more, "hasNewer": false })))
}

pub async fn thread(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let root = get_message(&state, id).await?.filter(|m| m.parent_id.is_none());
    let Some(root) = root else { fail!(not_found, "Fil introuvable") };
    require_member(&state, root.room_id, user.id).await?;
    let replies: Vec<MessageRow> = sqlx::query_as(&format!("SELECT {MESSAGE_COLS} FROM messages WHERE parent_id = ? ORDER BY id"))
        .bind(id)
        .fetch_all(&state.db)
        .await?;
    let following: Option<bool> = sqlx::query_scalar("SELECT following FROM thread_follows WHERE message_id = ? AND user_id = ?")
        .bind(id)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await?;
    Ok(Json(json!({
        "root": hydrate_messages(&state, &[root]).await?.pop(),
        "replies": hydrate_messages(&state, &replies).await?,
        "following": following.unwrap_or(false),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewMessage {
    #[serde(default)]
    body: String,
    parent_id: Option<i64>,
    #[serde(default)]
    attachment_ids: Vec<i64>,
    /// Message cité, dans le même salon.
    quoted_id: Option<i64>,
    /// Message vocal ou vidéo envoyé à côté du texte en cours : le brouillon reste.
    #[serde(default)]
    keep_draft: bool,
}

pub async fn create(State(state): State<AppState>, user: AuthUser, Path(room_id): Path<i64>, body: Bytes) -> AppResult<Response> {
    let input: NewMessage = parse(&body)?;
    let (room, member) = require_member(&state, room_id, user.id).await?;
    if mentions_everyone(&input.body) {
        super::roles::require(&user, "mention-all")?;
    }
    if !input.attachment_ids.is_empty() {
        super::roles::require(&user, "upload-files")?;
    }
    check_can_post(&user, &room, &member, input.parent_id.is_some())?;
    let attachment_ids: Vec<i64> = input.attachment_ids.into_iter().take(10).collect();
    let message = publish(
        &state,
        Post {
            room_id,
            parent_id: input.parent_id,
            text: &input.body,
            attachment_ids: &attachment_ids,
            quoted_id: input.quoted_id,
            poll: None,
            author: Author::User(user.id),
        },
    )
    .await?;
    if !input.keep_draft {
        super::drafts::clear(&state, user.id, room_id, input.parent_id).await;
    }
    Ok((StatusCode::CREATED, Json(json!({ "message": message }))).into_response())
}

#[derive(Deserialize)]
pub struct EditMessage {
    #[serde(default)]
    body: String,
}

pub async fn edit(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: EditMessage = parse(&body)?;
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Message introuvable") };
    let (room, _) = require_member(&state, msg.room_id, user.id).await?;
    if room.archived {
        fail!(forbidden, "Ce canal est archivé : on ne peut plus y écrire");
    }
    if msg.user_id != Some(user.id) {
        fail!(forbidden, "Vous ne pouvez modifier que vos propres messages");
    }
    super::roles::require(&user, "edit-own-messages")?;
    let text = input.body.trim().to_string();
    if mentions_everyone(&text) && !mentions_everyone(&msg.body) {
        super::roles::require(&user, "mention-all")?;
    }
    if text.chars().count() > MAX_BODY_CHARS {
        fail!(bad_request, "Message trop long");
    }
    if text.is_empty() {
        let files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM attachments WHERE message_id = ?")
            .bind(id)
            .fetch_one(&state.db)
            .await?;
        if files == 0 {
            fail!(bad_request, "Message vide");
        }
    }
    if text == msg.body {
        return Ok(Json(json!({ "message": hydrate_message(&state, id).await? })));
    }
    let now = now_ms();
    let mut tx = state.db.begin().await?;
    // L'ancienne version est gardée pour les modérateurs.
    sqlx::query("INSERT INTO message_edits (message_id, body, created_at, replaced_at) VALUES (?, ?, ?, ?)")
        .bind(id)
        .bind(&msg.body)
        .bind(msg.edited_at.unwrap_or(msg.created_at))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE messages SET body = ?, edited_at = ? WHERE id = ?")
        .bind(&text)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    save_mentions(&mut tx, id, user.id, &text, msg.room_id).await?;
    tx.commit().await?;

    let message = hydrate_message(&state, id).await?;
    send_to_room(&state, msg.room_id, &json!({ "type": "message.updated", "message": message }), None).await;
    push_room_state(&state, msg.room_id, None).await;
    Ok(Json(json!({ "message": message })))
}

/// GET /api/messages/{id}/history : versions précédentes d'un message modifié.
/// Réservé aux modérateurs du salon (et aux administrateurs), ainsi qu'à l'auteur.
pub async fn history(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Message introuvable") };
    let (room, member) = require_member(&state, msg.room_id, user.id).await?;
    if msg.user_id != Some(user.id) && !can_moderate(&user, &room, &member) {
        fail!(forbidden, "Historique réservé aux modérateurs");
    }
    let rows: Vec<(String, i64, i64)> =
        sqlx::query_as("SELECT body, created_at, replaced_at FROM message_edits WHERE message_id = ? ORDER BY id")
            .bind(id)
            .fetch_all(&state.db)
            .await?;
    let versions: Vec<Value> = rows
        .into_iter()
        .map(|(body, created, replaced)| json!({ "body": body, "writtenAt": created, "replacedAt": replaced }))
        .collect();
    Ok(Json(json!({
        "versions": versions,
        "current": { "body": msg.body, "writtenAt": msg.edited_at.unwrap_or(msg.created_at) }
    })))
}

/// Suppression réelle : le message, ses réponses et leurs fichiers disparaissent.
pub async fn remove(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Message introuvable") };
    let (room, member) = require_member(&state, msg.room_id, user.id).await?;
    let moderator = can_moderate(&user, &room, &member);
    if msg.user_id != Some(user.id) && !moderator {
        fail!(forbidden, "Suppression non autorisée");
    }
    if !moderator {
        super::roles::require(&user, "delete-own-messages")?;
    }
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT stored_name FROM attachments
         WHERE message_id = ? OR message_id IN (SELECT id FROM messages WHERE parent_id = ?)",
    )
    .bind(id)
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    sqlx::query("DELETE FROM messages WHERE id = ?").bind(id).execute(&state.db).await?;
    remove_stored_files(&state, files).await;

    send_to_room(
        &state,
        msg.room_id,
        &json!({ "type": "message.deleted", "messageId": id, "roomId": msg.room_id, "parentId": msg.parent_id }),
        None,
    )
    .await;
    if let Some(pid) = msg.parent_id {
        if let Some(parent) = hydrate_message(&state, pid).await? {
            send_to_room(&state, msg.room_id, &json!({ "type": "message.updated", "message": parent }), None).await;
        }
        threads::notify_followers(&state, pid).await;
    }
    push_room_state(&state, msg.room_id, None).await;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct React {
    #[serde(default)]
    emoji: String,
}

pub async fn react(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: React = parse(&body)?;
    super::roles::require(&user, "react")?;
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Message introuvable") };
    require_member(&state, msg.room_id, user.id).await?;
    let emoji = input.emoji;
    // Emoji Unicode, ou emoji personnalisé « :nom: ».
    let custom = emoji.len() <= 42
        && emoji.starts_with(':')
        && emoji.ends_with(':')
        && emoji.len() >= 4
        && emoji[1..emoji.len() - 1].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if emoji.is_empty() || (!custom && emoji.chars().count() > 16) || emoji.chars().any(char::is_whitespace) {
        fail!(bad_request, "Réaction invalide");
    }
    let removed = sqlx::query("DELETE FROM reactions WHERE message_id = ? AND user_id = ? AND emoji = ?")
        .bind(id)
        .bind(user.id)
        .bind(&emoji)
        .execute(&state.db)
        .await?
        .rows_affected();
    if removed == 0 {
        sqlx::query("INSERT IGNORE INTO reactions (message_id, user_id, emoji) VALUES (?, ?, ?)")
            .bind(id)
            .bind(user.id)
            .bind(&emoji)
            .execute(&state.db)
            .await?;
    }
    let message = hydrate_message(&state, id).await?;
    send_to_room(&state, msg.room_id, &json!({ "type": "message.updated", "message": message }), None).await;
    Ok(Json(json!({ "message": message })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
    room_id: Option<i64>,
    /// Auteur du message.
    user_id: Option<i64>,
    /// Seulement les messages avec un fichier joint.
    #[serde(default)]
    has_file: bool,
    /// Bornes de date (millisecondes).
    after: Option<i64>,
    before: Option<i64>,
}

/// Une valeur à lier dans la requête, dans l'ordre des « ? ».
enum Arg {
    Int(i64),
    Text(String),
}

/// Recherche plein texte (index FULLTEXT de MariaDB, insensible aux accents), avec filtres.
/// Les mots de moins de 3 lettres ne sont pas indexés : on bascule alors sur LIKE.
/// Sans texte, les filtres seuls suffisent (ex. « tous les fichiers de Paul ce mois-ci »).
pub async fn search(State(state): State<AppState>, user: AuthUser, Query(q): Query<SearchQuery>) -> AppResult<Json<Value>> {
    let text: String = q.q.trim().chars().take(200).collect();
    let words: Vec<String> = text
        .split_whitespace()
        // Ponctuation retirée aux extrémités seulement : « n°3 » ou « l'été » restent entiers.
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| !w.is_empty())
        .take(10)
        .collect();
    let has_filter = q.user_id.is_some() || q.has_file || q.after.is_some() || q.before.is_some();
    if words.is_empty() && !has_filter {
        return Ok(Json(json!({ "results": [] })));
    }

    let mut conds: Vec<String> = Vec::new();
    let mut args: Vec<Arg> = vec![Arg::Int(user.id)];
    if !words.is_empty() {
        // L'index plein texte ne sert que pour des mots simples d'au moins 3 lettres ;
        // sinon (mots courts, « n°3 », « l'été »...) on cherche le texte tel quel.
        let full_text = words.iter().all(|w| w.chars().count() >= 3 && w.chars().all(|c| c.is_alphanumeric() || c == '_'));
        if full_text {
            conds.push("MATCH(m.body) AGAINST (? IN BOOLEAN MODE)".into());
            args.push(Arg::Text(words.iter().map(|w| format!("+{w}*")).collect::<Vec<_>>().join(" ")));
        } else {
            for w in &words {
                conds.push("m.body LIKE ?".into());
                let escaped = w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
                args.push(Arg::Text(format!("%{escaped}%")));
            }
        }
    }
    if let Some(rid) = q.room_id {
        conds.push("m.room_id = ?".into());
        args.push(Arg::Int(rid));
    }
    if let Some(uid) = q.user_id {
        conds.push("m.user_id = ?".into());
        args.push(Arg::Int(uid));
    }
    if q.has_file {
        conds.push("EXISTS (SELECT 1 FROM attachments a WHERE a.message_id = m.id)".into());
    }
    if let Some(after) = q.after {
        conds.push("m.created_at >= ?".into());
        args.push(Arg::Int(after));
    }
    if let Some(before) = q.before {
        conds.push("m.created_at < ?".into());
        args.push(Arg::Int(before));
    }

    let sql = format!(
        "SELECT {MESSAGE_COLS_M}
         FROM messages m JOIN room_members rm ON rm.room_id = m.room_id AND rm.user_id = ?
         WHERE {} ORDER BY m.id DESC LIMIT 50",
        conds.join(" AND ")
    );
    let mut query = sqlx::query_as::<_, MessageRow>(&sql);
    for a in args {
        query = match a {
            Arg::Int(v) => query.bind(v),
            Arg::Text(v) => query.bind(v),
        };
    }
    let rows = query.fetch_all(&state.db).await?;
    Ok(Json(json!({ "results": hydrate_messages(&state, &rows).await? })))
}

/// Le texte mentionne tout le canal (@all, @here, @tous), comme pour les notifications.
pub fn mentions_everyone(text: &str) -> bool {
    MENTION_RE
        .captures_iter(text)
        .any(|cap| matches!(cap[1].trim_end_matches('.').to_lowercase().as_str(), "all" | "here" | "tous"))
}
