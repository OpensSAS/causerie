//! Messages programmés et rappels.
//!
//! - Message programmé : écrit maintenant, publié automatiquement à l'heure choisie, au nom
//!   de son auteur. Il reste modifiable et annulable jusque-là.
//! - Rappel : « rappelle-moi ce message demain à 9 h ». À l'heure dite, Causerie l'écrit dans
//!   la conversation avec soi-même (ce qui déclenche aussi la notification).
//!
//! Une tâche de fond (`run_due`, toutes les 15 secondes) envoie ce qui est arrivé à échéance.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

use super::{
    add_member, check_can_post, ok, parse, push_room_state,
    publish::{publish, Author, Post, MAX_BODY_CHARS},
    require_member,
};
use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    fail,
    model::{bind_all, get_member, get_message, get_room, get_user, placeholders},
    state::{now_ms, AppState},
};

/// Nom affiché sur les rappels.
pub const REMINDER_NAME: &str = "Rappels";
/// Au plus un an à l'avance.
const MAX_AHEAD_MS: i64 = 366 * 86_400_000;

fn check_time(at: i64) -> AppResult<()> {
    let now = now_ms();
    if at < now - 60_000 {
        fail!(bad_request, "Cette heure est déjà passée");
    }
    if at > now + MAX_AHEAD_MS {
        fail!(bad_request, "Un an à l'avance au plus");
    }
    Ok(())
}

async fn notify(state: &AppState, user_id: i64) {
    state.hub.send_to_user(user_id, &json!({ "type": "scheduled.changed" })).await;
}

/* Messages programmés --------------------------------------------------------- */

#[derive(sqlx::FromRow)]
struct ScheduledRow {
    id: i64,
    user_id: i64,
    room_id: i64,
    parent_id: Option<i64>,
    body: String,
    send_at: i64,
    created_at: i64,
    error: String,
}

const SCHEDULED_COLS: &str = "id, user_id, room_id, parent_id, body, send_at, created_at, error";

/// Fichiers réservés par des messages programmés : id du message programmé -> fichiers.
async fn files_of(state: &AppState, ids: &[i64]) -> AppResult<HashMap<i64, Vec<Value>>> {
    let mut out: HashMap<i64, Vec<Value>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let sql = format!(
        "SELECT id, scheduled_id, filename, mime, size FROM attachments WHERE scheduled_id IN ({}) ORDER BY id",
        placeholders(ids.len())
    );
    let rows: Vec<(i64, i64, String, String, i64)> = bind_all(sqlx::query_as(&sql), ids).fetch_all(&state.db).await?;
    for (id, sid, filename, mime, size) in rows {
        out.entry(sid).or_default().push(json!({ "id": id, "filename": filename, "mime": mime, "size": size }));
    }
    Ok(out)
}

async fn one_json(state: &AppState, r: &ScheduledRow) -> AppResult<Value> {
    let mut files = files_of(state, &[r.id]).await?;
    Ok(scheduled_json(r, files.remove(&r.id).unwrap_or_default()))
}

fn scheduled_json(r: &ScheduledRow, files: Vec<Value>) -> Value {
    json!({
        "id": r.id,
        "roomId": r.room_id,
        "parentId": r.parent_id,
        "body": r.body,
        "attachments": files,
        "sendAt": r.send_at,
        "createdAt": r.created_at,
        "error": if r.error.is_empty() { None } else { Some(&r.error) },
    })
}

async fn own_scheduled(state: &AppState, id: i64, user_id: i64) -> AppResult<ScheduledRow> {
    sqlx::query_as(&format!("SELECT {SCHEDULED_COLS} FROM scheduled_messages WHERE id = ? AND user_id = ?"))
        .bind(id)
        .bind(user_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Message programmé introuvable"))
}

/// GET /api/scheduled : mes messages programmés et mes rappels à venir.
pub async fn list(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let rows: Vec<ScheduledRow> =
        sqlx::query_as(&format!("SELECT {SCHEDULED_COLS} FROM scheduled_messages WHERE user_id = ? ORDER BY send_at"))
            .bind(user.id)
            .fetch_all(&state.db)
            .await?;
    let reminders: Vec<(i64, i64, i64, i64, String)> = sqlx::query_as(
        "SELECT r.id, r.message_id, r.remind_at, m.room_id, m.body FROM reminders r
         JOIN messages m ON m.id = r.message_id
         JOIN room_members rm ON rm.room_id = m.room_id AND rm.user_id = r.user_id
         WHERE r.user_id = ? ORDER BY r.remind_at",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let mut files = files_of(&state, &rows.iter().map(|r| r.id).collect::<Vec<_>>()).await?;
    Ok(Json(json!({
        "scheduled": rows.iter().map(|r| scheduled_json(r, files.remove(&r.id).unwrap_or_default())).collect::<Vec<_>>(),
        "reminders": reminders.into_iter().map(|(id, mid, at, room, body)| json!({
            "id": id, "messageId": mid, "remindAt": at, "roomId": room,
            "excerpt": body.chars().take(140).collect::<String>(),
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewScheduled {
    room_id: i64,
    parent_id: Option<i64>,
    #[serde(default)]
    body: String,
    send_at: i64,
    #[serde(default)]
    attachment_ids: Vec<i64>,
}

/// Texte d'un message programmé ; vide permis s'il porte des fichiers.
fn check_body(body: &str, has_files: bool) -> AppResult<String> {
    let text = body.trim();
    if text.is_empty() && !has_files {
        fail!(bad_request, "Message vide");
    }
    if text.chars().count() > MAX_BODY_CHARS {
        fail!(bad_request, "Message trop long");
    }
    Ok(text.to_string())
}

/// POST /api/scheduled
pub async fn create(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Response> {
    let input: NewScheduled = parse(&body)?;
    let (room, member) = require_member(&state, input.room_id, user.id).await?;
    check_can_post(&user, &room, &member, input.parent_id.is_some())?;
    if input.attachment_ids.len() > 10 {
        fail!(bad_request, "10 fichiers au plus");
    }
    let text = check_body(&input.body, !input.attachment_ids.is_empty())?;
    if super::messages::mentions_everyone(&text) {
        super::roles::require(&user, "mention-all")?;
    }
    check_time(input.send_at)?;
    if let Some(pid) = input.parent_id {
        if get_message(&state, pid).await?.filter(|m| m.room_id == input.room_id).is_none() {
            fail!(not_found, "Message parent introuvable");
        }
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM scheduled_messages WHERE user_id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    if count >= 200 {
        fail!(bad_request, "200 messages programmés au plus");
    }
    let mut tx = state.db.begin().await?;
    let id = sqlx::query(
        "INSERT INTO scheduled_messages (user_id, room_id, parent_id, body, send_at, created_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(user.id)
    .bind(input.room_id)
    .bind(input.parent_id)
    .bind(&text)
    .bind(input.send_at)
    .bind(now_ms())
    .execute(&mut *tx)
    .await?
    .last_insert_id() as i64;
    // Les fichiers déjà envoyés par cette personne, pas encore rattachés, sont mis de côté.
    for aid in &input.attachment_ids {
        let reserved = sqlx::query(
            "UPDATE attachments SET scheduled_id = ? WHERE id = ? AND uploader_id = ? AND message_id IS NULL AND scheduled_id IS NULL",
        )
        .bind(id)
        .bind(aid)
        .bind(user.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if reserved == 0 {
            fail!(bad_request, "Fichier joint introuvable ou déjà utilisé");
        }
    }
    tx.commit().await?;
    super::drafts::clear(&state, user.id, input.room_id, input.parent_id).await;
    notify(&state, user.id).await;
    let row = own_scheduled(&state, id, user.id).await?;
    Ok((StatusCode::CREATED, Json(json!({ "scheduled": one_json(&state, &row).await? }))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateScheduled {
    body: Option<String>,
    send_at: Option<i64>,
}

/// PATCH /api/scheduled/{id}
pub async fn update(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateScheduled = parse(&body)?;
    let row = own_scheduled(&state, id, user.id).await?;
    if let Some(b) = &input.body {
        let has_files = !files_of(&state, &[row.id]).await?.is_empty();
        let text = check_body(b, has_files)?;
        if super::messages::mentions_everyone(&text) {
            super::roles::require(&user, "mention-all")?;
        }
        sqlx::query("UPDATE scheduled_messages SET body = ? WHERE id = ?").bind(text).bind(id).execute(&state.db).await?;
    }
    if let Some(at) = input.send_at {
        check_time(at)?;
        sqlx::query("UPDATE scheduled_messages SET send_at = ?, error = '' WHERE id = ?").bind(at).bind(id).execute(&state.db).await?;
    }
    notify(&state, user.id).await;
    let row = own_scheduled(&state, id, user.id).await?;
    Ok(Json(json!({ "scheduled": one_json(&state, &row).await? })))
}

/// DELETE /api/scheduled/{id}
pub async fn remove(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    own_scheduled(&state, id, user.id).await?;
    sqlx::query("DELETE FROM scheduled_messages WHERE id = ?").bind(id).execute(&state.db).await?;
    notify(&state, user.id).await;
    Ok(ok())
}

/// POST /api/scheduled/{id}/send : envoyer tout de suite.
pub async fn send_now(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let row = own_scheduled(&state, id, user.id).await?;
    let message = send_scheduled(&state, &row).await?;
    notify(&state, user.id).await;
    Ok(Json(json!({ "message": message })))
}

/// Publie un message programmé puis le retire de la liste.
/// Les droits sont revérifiés : on a pu quitter le canal ou il a pu être archivé entre-temps.
async fn send_scheduled(state: &AppState, row: &ScheduledRow) -> AppResult<Value> {
    let Some(user) = get_user(state, row.user_id).await? else { fail!(not_found, "Utilisateur introuvable") };
    if user.disabled {
        fail!(forbidden, "Compte désactivé");
    }
    let (room, member) = match (get_room(state, row.room_id).await?, get_member(state, row.room_id, row.user_id).await?) {
        (Some(r), Some(m)) => (r, m),
        _ => fail!(forbidden, "Vous n'êtes plus membre de ce salon"),
    };
    let auth = AuthUser {
        id: user.id,
        username: user.username,
        display_name: user.display_name,
        role: user.role,
        token: String::new(),
    };
    check_can_post(&auth, &room, &member, row.parent_id.is_some())?;
    let files: Vec<i64> = sqlx::query_scalar("SELECT id FROM attachments WHERE scheduled_id = ? ORDER BY id")
        .bind(row.id)
        .fetch_all(&state.db)
        .await?;
    // Retiré d'abord : jamais deux envois, même si deux tâches se croisent.
    let taken = sqlx::query("DELETE FROM scheduled_messages WHERE id = ?").bind(row.id).execute(&state.db).await?.rows_affected();
    if taken == 0 {
        fail!(not_found, "Déjà envoyé");
    }
    let mut post = Post::text(row.room_id, row.parent_id, &row.body, Author::User(row.user_id));
    post.attachment_ids = &files;
    publish(state, post).await
}

/* Rappels -------------------------------------------------------------------- */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewReminder {
    remind_at: i64,
}

/// PUT /api/messages/{id}/reminder : crée ou déplace mon rappel sur ce message.
pub async fn set_reminder(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: NewReminder = parse(&body)?;
    let Some(msg) = get_message(&state, id).await? else { fail!(not_found, "Message introuvable") };
    require_member(&state, msg.room_id, user.id).await?;
    check_time(input.remind_at)?;
    sqlx::query(
        "INSERT INTO reminders (user_id, message_id, remind_at, created_at) VALUES (?, ?, ?, ?)
         ON DUPLICATE KEY UPDATE remind_at = VALUES(remind_at)",
    )
    .bind(user.id)
    .bind(id)
    .bind(input.remind_at)
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    notify(&state, user.id).await;
    Ok(ok())
}

/// DELETE /api/messages/{id}/reminder
pub async fn remove_reminder(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    sqlx::query("DELETE FROM reminders WHERE user_id = ? AND message_id = ?").bind(user.id).bind(id).execute(&state.db).await?;
    notify(&state, user.id).await;
    Ok(ok())
}

/// Conversation avec soi-même (créée au besoin).
async fn self_dm(state: &AppState, user_id: i64) -> AppResult<i64> {
    let key = format!("{user_id}:{user_id}");
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM rooms WHERE dm_key = ?").bind(&key).fetch_optional(&state.db).await? {
        let mut conn = state.db.acquire().await?;
        add_member(&mut conn, id, user_id, "member").await?;
        return Ok(id);
    }
    let mut tx = state.db.begin().await?;
    let id = sqlx::query("INSERT INTO rooms (type, dm_key, created_by, created_at) VALUES ('dm', ?, ?, ?)")
        .bind(&key)
        .bind(user_id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?
        .last_insert_id() as i64;
    add_member(&mut tx, id, user_id, "member").await?;
    tx.commit().await?;
    push_room_state(state, id, Some(vec![user_id])).await;
    Ok(id)
}

/// Écrit le rappel dans la conversation avec soi-même.
async fn deliver_reminder(state: &AppState, user_id: i64, message_id: i64) -> AppResult<()> {
    let Some(msg) = get_message(state, message_id).await? else { return Ok(()) };
    // Plus membre du salon : le rappel ne doit rien révéler.
    if get_member(state, msg.room_id, user_id).await?.is_none() {
        return Ok(());
    }
    let room = get_room(state, msg.room_id).await?;
    let place = match room.as_ref() {
        Some(r) if r.kind == "dm" => "une conversation privée".to_string(),
        Some(r) => format!("#{}", r.name.clone().unwrap_or_default()),
        None => return Ok(()),
    };
    let author = match (msg.user_id, &msg.bot_name) {
        (Some(uid), _) => get_user(state, uid).await?.map(|u| u.display_name).unwrap_or_else(|| "?".into()),
        (None, Some(name)) => name.clone(),
        _ => "?".into(),
    };
    let mut excerpt: String = msg.body.chars().take(300).collect();
    if msg.body.chars().count() > 300 {
        excerpt.push('…');
    }
    let quoted = excerpt.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n");
    let link = match &state.config.public_url {
        Some(base) => format!("\n\n[Ouvrir le message]({base}/?m={message_id})"),
        None => String::new(),
    };
    let text = format!("⏰ Rappel : message de **{author}** dans {place}\n\n{quoted}{link}");
    let dm = self_dm(state, user_id).await?;
    publish(state, Post::text(dm, None, &text, Author::Named { webhook_id: None, name: REMINDER_NAME })).await?;
    Ok(())
}

/* Tâche de fond -------------------------------------------------------------- */

/// Envoie les messages programmés et les rappels arrivés à échéance.
pub async fn run_due(state: &AppState) {
    let now = now_ms();
    let due: Vec<ScheduledRow> = sqlx::query_as(&format!(
        "SELECT {SCHEDULED_COLS} FROM scheduled_messages WHERE send_at <= ? AND error = '' ORDER BY send_at LIMIT 100"
    ))
    .bind(now)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    for row in due {
        if let Err(e) = send_scheduled(state, &row).await {
            // Gardé, avec la raison : l'auteur peut corriger, renvoyer ou annuler.
            let reason: String = e.message.chars().take(250).collect();
            let _ = sqlx::query("UPDATE scheduled_messages SET error = ? WHERE id = ?").bind(reason).bind(row.id).execute(&state.db).await;
        }
        notify(state, row.user_id).await;
    }

    let reminders: Vec<(i64, i64, i64)> =
        sqlx::query_as("SELECT id, user_id, message_id FROM reminders WHERE remind_at <= ? ORDER BY remind_at LIMIT 100")
            .bind(now)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();
    for (id, user_id, message_id) in reminders {
        let taken = sqlx::query("DELETE FROM reminders WHERE id = ?").bind(id).execute(&state.db).await.map(|r| r.rows_affected()).unwrap_or(0);
        if taken == 0 {
            continue;
        }
        if let Err(e) = deliver_reminder(state, user_id, message_id).await {
            tracing::warn!("rappel {id} : {}", e.message);
        }
        notify(state, user_id).await;
    }
}
