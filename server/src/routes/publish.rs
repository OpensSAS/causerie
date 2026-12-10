//! Publication d'un message, commune à tous les chemins : envoi normal, message programmé,
//! sondage, bot, webhook, réponse d'une commande « / », rappel.
//!
//! Les droits (membre du salon, canal archivé, annonces) sont vérifiés par l'appelant.

use serde_json::{json, Value};

use super::{messages::save_mentions, polls, push_room_state, threads};
use crate::{
    error::{AppError, AppResult},
    fail,
    model::{get_message, hydrate_message},
    push,
    realtime::send_to_room,
    state::{now_ms, AppState},
};

pub const MAX_BODY_CHARS: usize = 10_000;

/// Qui publie.
pub enum Author<'a> {
    /// Un utilisateur (ou un bot, qui est un utilisateur).
    User(i64),
    /// Un nom affiché sans compte : webhook, réponse de commande, rappel.
    Named { webhook_id: Option<i64>, name: &'a str },
}

pub struct Post<'a> {
    pub room_id: i64,
    pub parent_id: Option<i64>,
    pub text: &'a str,
    pub attachment_ids: &'a [i64],
    pub quoted_id: Option<i64>,
    pub poll: Option<&'a polls::NewPoll>,
    pub author: Author<'a>,
}

impl<'a> Post<'a> {
    pub fn text(room_id: i64, parent_id: Option<i64>, text: &'a str, author: Author<'a>) -> Self {
        Post { room_id, parent_id, text, attachment_ids: &[], quoted_id: None, poll: None, author }
    }
}

/// Enregistre le message, prévient les membres (temps réel, push, fils suivis, webhooks sortants)
/// et renvoie le message tel que l'API le présente.
pub async fn publish(state: &AppState, post: Post<'_>) -> AppResult<Value> {
    let text = post.text.trim();
    if text.chars().count() > MAX_BODY_CHARS {
        fail!(bad_request, "Message trop long");
    }
    if text.is_empty() && post.attachment_ids.is_empty() {
        fail!(bad_request, "Message vide");
    }
    let room_id = post.room_id;
    // Un seul niveau de fil : répondre à une réponse, c'est répondre au fil.
    let root = match post.parent_id {
        Some(pid) => {
            let Some(parent) = get_message(state, pid).await?.filter(|p| p.room_id == room_id) else {
                fail!(not_found, "Message parent introuvable")
            };
            match parent.parent_id {
                Some(root_id) => get_message(state, root_id).await?,
                None => Some(parent),
            }
        }
        None => None,
    };
    let parent_id = root.as_ref().map(|r| r.id);
    if let Some(qid) = post.quoted_id {
        if get_message(state, qid).await?.filter(|q| q.room_id == room_id).is_none() {
            fail!(bad_request, "Message cité introuvable dans ce salon");
        }
    }
    let (user_id, webhook_id, bot_name) = match &post.author {
        Author::User(id) => (Some(*id), None, None),
        Author::Named { webhook_id, name } => (None, *webhook_id, Some(name.chars().take(80).collect::<String>())),
    };

    let mut tx = state.db.begin().await?;
    let id = sqlx::query(
        "INSERT INTO messages (room_id, user_id, parent_id, body, created_at, quoted_id, webhook_id, bot_name)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(room_id)
    .bind(user_id)
    .bind(parent_id)
    .bind(text)
    .bind(now_ms())
    .bind(post.quoted_id)
    .bind(webhook_id)
    .bind(&bot_name)
    .execute(&mut *tx)
    .await?
    .last_insert_id() as i64;
    for aid in post.attachment_ids.iter().take(10) {
        let changed = sqlx::query("UPDATE attachments SET message_id = ? WHERE id = ? AND uploader_id = ? AND message_id IS NULL")
            .bind(id)
            .bind(aid)
            .bind(user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if changed == 0 {
            fail!(bad_request, "Pièce jointe invalide");
        }
    }
    if let Some(poll) = post.poll {
        polls::insert(&mut tx, id, poll).await?;
    }
    let mentioned = save_mentions(&mut tx, id, user_id.unwrap_or(0), text, room_id).await?;
    if let (Some(uid), None) = (user_id, parent_id) {
        // L'auteur a forcément lu jusqu'à son propre message.
        sqlx::query(
            "UPDATE room_members SET last_read_id = GREATEST(last_read_id, ?), marked_unread = FALSE
             WHERE room_id = ? AND user_id = ?",
        )
        .bind(id)
        .bind(room_id)
        .bind(uid)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    let message = hydrate_message(state, id).await?.ok_or_else(|| AppError::internal("message introuvable"))?;
    send_to_room(state, room_id, &json!({ "type": "message.created", "message": message, "mentionedUserIds": mentioned }), None).await;
    if let Some(root) = &root {
        if let Some(parent) = hydrate_message(state, root.id).await? {
            send_to_room(state, room_id, &json!({ "type": "message.updated", "message": parent }), None).await;
        }
    }
    push_room_state(state, room_id, None).await;
    if let Some(root) = &root {
        threads::after_reply(state, root, id, user_id, &mentioned).await?;
    }
    push::notify_message(state.clone(), message.clone(), mentioned);
    // Les messages d'un bot, d'un webhook ou d'une commande ne déclenchent pas de webhook sortant.
    if user_id.is_some() {
        super::webhooks::fire_outgoing(state, &message);
    }
    Ok(message)
}
