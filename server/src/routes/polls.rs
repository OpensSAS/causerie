//! Sondages : une question (le texte du message) et des choix.
//! Le créateur choisit : un seul choix ou plusieurs, votes nominatifs ou anonymes.

use std::collections::HashMap;

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::MySqlConnection;

use super::{
    can_moderate, check_can_post, parse,
    publish::{publish, Author, Post},
    require_member,
};
use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    model::{get_message, hydrate_message, placeholders},
    realtime::send_to_room,
    state::{now_ms, AppState},
};

const MAX_OPTIONS: usize = 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPoll {
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub anonymous: bool,
}

impl NewPoll {
    /// Choix nettoyés : sans vide ni doublon, 2 à 20.
    fn clean(mut self) -> AppResult<Self> {
        let mut seen: Vec<String> = Vec::new();
        for o in self.options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()) {
            if o.chars().count() > 200 {
                fail!(bad_request, "Choix trop long (200 caractères au plus)");
            }
            if !seen.iter().any(|s| s.to_lowercase() == o.to_lowercase()) {
                seen.push(o.to_string());
            }
        }
        if seen.len() < 2 {
            fail!(bad_request, "Il faut au moins deux choix différents");
        }
        if seen.len() > MAX_OPTIONS {
            fail!(bad_request, "20 choix au plus");
        }
        self.options = seen;
        Ok(self)
    }
}

/// Enregistre le sondage d'un message (dans la transaction de publication).
pub async fn insert(conn: &mut MySqlConnection, message_id: i64, poll: &NewPoll) -> AppResult<()> {
    sqlx::query("INSERT INTO polls (message_id, multiple, anonymous) VALUES (?, ?, ?)")
        .bind(message_id)
        .bind(poll.multiple)
        .bind(poll.anonymous)
        .execute(&mut *conn)
        .await?;
    for (i, label) in poll.options.iter().enumerate() {
        sqlx::query("INSERT INTO poll_options (message_id, position, label) VALUES (?, ?, ?)")
            .bind(message_id)
            .bind(i as i32)
            .bind(label)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Sondages des messages donnés, pour l'affichage (sans les votants d'un sondage anonyme).
pub async fn for_messages(state: &AppState, ids: &[i64]) -> AppResult<HashMap<i64, Value>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let marks = placeholders(ids.len());
    let sql = format!("SELECT message_id, multiple, anonymous, closed_at FROM polls WHERE message_id IN ({marks})");
    let mut q = sqlx::query_as::<_, (i64, bool, bool, Option<i64>)>(&sql);
    for id in ids {
        q = q.bind(id);
    }
    let polls = q.fetch_all(&state.db).await?;
    if polls.is_empty() {
        return Ok(out);
    }
    let poll_ids: Vec<i64> = polls.iter().map(|p| p.0).collect();
    let marks = placeholders(poll_ids.len());
    let sql = format!("SELECT id, message_id, label FROM poll_options WHERE message_id IN ({marks}) ORDER BY message_id, position");
    let mut q = sqlx::query_as::<_, (i64, i64, String)>(&sql);
    for id in &poll_ids {
        q = q.bind(id);
    }
    let options = q.fetch_all(&state.db).await?;
    let sql = format!("SELECT message_id, option_id, user_id FROM poll_votes WHERE message_id IN ({marks}) ORDER BY created_at");
    let mut q = sqlx::query_as::<_, (i64, i64, i64)>(&sql);
    for id in &poll_ids {
        q = q.bind(id);
    }
    let votes = q.fetch_all(&state.db).await?;

    for (mid, multiple, anonymous, closed_at) in polls {
        let mut voters: Vec<i64> = votes.iter().filter(|v| v.0 == mid).map(|v| v.2).collect();
        voters.sort_unstable();
        voters.dedup();
        let opts: Vec<Value> = options
            .iter()
            .filter(|o| o.1 == mid)
            .map(|(oid, _, label)| {
                let users: Vec<i64> = votes.iter().filter(|v| v.1 == *oid).map(|v| v.2).collect();
                let mut o = json!({ "id": oid, "label": label, "count": users.len() });
                if !anonymous {
                    o["userIds"] = json!(users);
                }
                o
            })
            .collect();
        out.insert(
            mid,
            json!({
                "multiple": multiple,
                "anonymous": anonymous,
                "closedAt": closed_at,
                "voterCount": voters.len(),
                "options": opts,
            }),
        );
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePoll {
    #[serde(default)]
    question: String,
    parent_id: Option<i64>,
    #[serde(flatten)]
    poll: NewPoll,
}

/// POST /api/rooms/{id}/polls
pub async fn create(State(state): State<AppState>, user: AuthUser, Path(room_id): Path<i64>, body: Bytes) -> AppResult<Response> {
    let input: CreatePoll = parse(&body)?;
    super::roles::require(&user, "create-polls")?;
    let (room, member) = require_member(&state, room_id, user.id).await?;
    check_can_post(&user, &room, &member, input.parent_id.is_some())?;
    let question = input.question.trim();
    if super::messages::mentions_everyone(question) {
        super::roles::require(&user, "mention-all")?;
    }
    if question.is_empty() {
        fail!(bad_request, "La question est vide");
    }
    if question.chars().count() > 500 {
        fail!(bad_request, "Question trop longue (500 caractères au plus)");
    }
    let poll = input.poll.clean()?;
    let message = publish(
        &state,
        Post { poll: Some(&poll), ..Post::text(room_id, input.parent_id, question, Author::User(user.id)) },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "message": message }))).into_response())
}

async fn poll_state(state: &AppState, message_id: i64) -> AppResult<(i64, bool, Option<i64>)> {
    let Some(msg) = get_message(state, message_id).await? else { fail!(not_found, "Sondage introuvable") };
    let row: Option<(bool, Option<i64>)> = sqlx::query_as("SELECT multiple, closed_at FROM polls WHERE message_id = ?")
        .bind(message_id)
        .fetch_optional(&state.db)
        .await?;
    let Some((multiple, closed)) = row else { fail!(not_found, "Ce message n'est pas un sondage") };
    Ok((msg.room_id, multiple, closed))
}

async fn my_votes(state: &AppState, message_id: i64, user_id: i64) -> AppResult<Vec<i64>> {
    Ok(sqlx::query_scalar("SELECT option_id FROM poll_votes WHERE message_id = ? AND user_id = ?")
        .bind(message_id)
        .bind(user_id)
        .fetch_all(&state.db)
        .await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vote {
    #[serde(default)]
    option_ids: Vec<i64>,
}

/// POST /api/messages/{id}/vote : remplace mes votes (liste vide : retire mon vote).
pub async fn vote(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: Vote = parse(&body)?;
    let (room_id, multiple, closed) = poll_state(&state, id).await?;
    let (room, _) = require_member(&state, room_id, user.id).await?;
    if closed.is_some() {
        fail!(forbidden, "Ce sondage est clos");
    }
    if room.archived {
        fail!(forbidden, "Ce canal est archivé");
    }
    let mut chosen = input.option_ids;
    chosen.sort_unstable();
    chosen.dedup();
    if !multiple && chosen.len() > 1 {
        fail!(bad_request, "Un seul choix possible");
    }
    let valid: Vec<i64> = sqlx::query_scalar("SELECT id FROM poll_options WHERE message_id = ?")
        .bind(id)
        .fetch_all(&state.db)
        .await?;
    if chosen.iter().any(|c| !valid.contains(c)) {
        fail!(bad_request, "Choix inconnu");
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("DELETE FROM poll_votes WHERE message_id = ? AND user_id = ?").bind(id).bind(user.id).execute(&mut *tx).await?;
    let now = now_ms();
    for oid in &chosen {
        sqlx::query("INSERT INTO poll_votes (option_id, user_id, message_id, created_at) VALUES (?, ?, ?, ?)")
            .bind(oid)
            .bind(user.id)
            .bind(id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let message = hydrate_message(&state, id).await?;
    send_to_room(&state, room_id, &json!({ "type": "message.updated", "message": message }), None).await;
    Ok(Json(json!({ "message": message, "myVotes": chosen })))
}

/// GET /api/messages/{id}/vote : mes votes (utile pour un sondage anonyme).
pub async fn mine(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let (room_id, _, _) = poll_state(&state, id).await?;
    require_member(&state, room_id, user.id).await?;
    Ok(Json(json!({ "myVotes": my_votes(&state, id, user.id).await? })))
}

#[derive(Deserialize)]
pub struct Close {
    #[serde(default = "yes")]
    closed: bool,
}

fn yes() -> bool {
    true
}

/// POST /api/messages/{id}/poll : clore (ou rouvrir) — l'auteur ou un modérateur.
pub async fn close(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: Close = parse(&body)?;
    let (room_id, _, _) = poll_state(&state, id).await?;
    let (room, member) = require_member(&state, room_id, user.id).await?;
    let msg = get_message(&state, id).await?;
    let is_author = msg.and_then(|m| m.user_id) == Some(user.id);
    if !is_author && !can_moderate(&user, &room, &member) {
        fail!(forbidden, "Seul l'auteur ou un modérateur peut clore ce sondage");
    }
    sqlx::query("UPDATE polls SET closed_at = ? WHERE message_id = ?")
        .bind(if input.closed { Some(now_ms()) } else { None })
        .bind(id)
        .execute(&state.db)
        .await?;
    let message = hydrate_message(&state, id).await?;
    send_to_room(&state, room_id, &json!({ "type": "message.updated", "message": message }), None).await;
    Ok(Json(json!({ "message": message })))
}
