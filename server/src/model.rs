//! Lecture des données et mise en forme JSON pour l'API.

use std::collections::HashMap;

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use sqlx::{mysql::MySqlArguments, query::QueryAs, MySql};

use crate::{error::AppResult, state::AppState};

/// Liste de `?` pour une clause IN.
pub fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

pub fn bind_all<'q, O>(mut q: QueryAs<'q, MySql, O, MySqlArguments>, ids: &'q [i64]) -> QueryAs<'q, MySql, O, MySqlArguments> {
    for id in ids {
        q = q.bind(id);
    }
    q
}

#[derive(sqlx::FromRow, Clone)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub disabled: bool,
    pub created_at: i64,
    pub avatar: Option<String>,
    pub status: String,
    pub status_text: String,
    /// Privée : visible de la personne elle-même et des administrateurs.
    pub email: Option<String>,
    /// Compte technique (bot), utilisé avec un jeton d'API.
    pub bot: bool,
    /// Compte invité : fin de validité (None : sans fin).
    pub expires_at: Option<i64>,
    pub job_title: String,
    pub bio: String,
    pub status_emoji: String,
    /// Fin du statut personnalisé (texte et emoji effacés ensuite).
    pub status_until: Option<i64>,
}

pub const USER_COLS: &str = "id, username, display_name, role, disabled, created_at, avatar, status, status_text, email, bot, expires_at, job_title, bio, status_emoji, status_until";

/// Présence affichée : offline | online | away | busy.
/// « auto » devient « absent » quand toutes les fenêtres ouvertes sont inactives.
pub async fn presence(state: &AppState, user_id: i64, status: &str) -> &'static str {
    if !state.hub.is_online(user_id).await {
        return "offline";
    }
    match status {
        "away" => "away",
        "busy" => "busy",
        _ if state.hub.is_active(user_id).await => "online",
        _ => "away",
    }
}

pub async fn public_user(state: &AppState, u: &UserRow) -> Value {
    // Statut personnalisé échu : plus affiché (effacé en base par la tâche périodique).
    let expired = u.status_until.is_some_and(|t| t <= crate::state::now_ms());
    json!({
        "id": u.id,
        "username": u.username,
        "displayName": u.display_name,
        "role": u.role,
        "online": state.hub.is_online(u.id).await,
        "presence": presence(state, u.id, &u.status).await,
        "status": u.status,
        "statusText": if expired { "" } else { &u.status_text },
        "statusEmoji": if expired { "" } else { &u.status_emoji },
        "statusUntil": if expired { None } else { u.status_until },
        "jobTitle": u.job_title,
        "bio": u.bio,
        "avatarUrl": u.avatar.as_ref().map(|a| format!("/api/avatars/{a}")),
        "bot": u.bot,
    })
}

pub async fn get_user(state: &AppState, id: i64) -> AppResult<Option<UserRow>> {
    Ok(sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE id = ?"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?)
}

#[derive(sqlx::FromRow, Clone)]
pub struct RoomRow {
    pub id: i64,
    #[sqlx(rename = "type")]
    pub kind: String,
    pub name: Option<String>,
    pub topic: String,
    pub created_by: Option<i64>,
    pub created_at: i64,
    /// Canal « annonces » : seuls propriétaires et modérateurs y publient.
    pub read_only: bool,
    /// Canal archivé : consultable, plus personne n'y écrit.
    pub archived: bool,
    /// Canal principal d'une équipe.
    pub is_team: bool,
    /// Canal rattaché à une équipe (id du canal principal).
    pub team_id: Option<i64>,
    /// Rejoint automatiquement par les membres de l'équipe.
    pub auto_join: bool,
    /// Discussion : salon d'origine.
    pub parent_id: Option<i64>,
    /// Discussion : nom libre affiché.
    pub title: Option<String>,
    /// Durée de conservation propre (jours ; None : règle générale ; 0 : sans limite).
    pub retention_days: Option<i32>,
}

pub async fn get_room(state: &AppState, id: i64) -> AppResult<Option<RoomRow>> {
    Ok(sqlx::query_as("SELECT id, type, name, topic, created_by, created_at, read_only, archived, is_team, team_id, auto_join, parent_id, title, retention_days FROM rooms WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?)
}

#[derive(sqlx::FromRow, Clone)]
pub struct MemberRow {
    pub role: String,
    pub last_read_id: i64,
    pub marked_unread: bool,
    pub notify: String,
    pub favorite: bool,
}

pub async fn get_member(state: &AppState, room_id: i64, user_id: i64) -> AppResult<Option<MemberRow>> {
    Ok(sqlx::query_as("SELECT role, last_read_id, marked_unread, notify, favorite FROM room_members WHERE room_id = ? AND user_id = ?")
        .bind(room_id)
        .bind(user_id)
        .fetch_optional(&state.db)
        .await?)
}

/// Vue d'un salon pour un membre : compteurs de non-lus, correspondant d'un message direct...
pub async fn room_for_user(state: &AppState, room_id: i64, user_id: i64) -> AppResult<Option<Value>> {
    let (Some(room), Some(member)) = (get_room(state, room_id).await?, get_member(state, room_id, user_id).await?) else {
        return Ok(None);
    };

    let unread: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages
         WHERE room_id = ? AND parent_id IS NULL AND id > ? AND (user_id IS NULL OR user_id <> ?)",
    )
    .bind(room_id)
    .bind(member.last_read_id)
    .bind(user_id)
    .fetch_one(&state.db)
    .await?;

    let mentions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mentions mn JOIN messages m ON m.id = mn.message_id
         WHERE mn.user_id = ? AND m.room_id = ? AND m.id > ? AND (m.user_id IS NULL OR m.user_id <> ?)",
    )
    .bind(user_id)
    .bind(room_id)
    .bind(member.last_read_id)
    .bind(user_id)
    .fetch_one(&state.db)
    .await?;

    let last: Option<i64> = sqlx::query_scalar("SELECT MAX(created_at) FROM messages WHERE room_id = ?")
        .bind(room_id)
        .fetch_one(&state.db)
        .await?;
    // Dernier message (affichage « Étendu » de la barre latérale).
    let last_message: Option<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT LEFT(m.body, 120), u.display_name, EXISTS(SELECT 1 FROM attachments a WHERE a.message_id = m.id)
         FROM messages m LEFT JOIN users u ON u.id = m.user_id
         WHERE m.room_id = ? AND m.parent_id IS NULL ORDER BY m.id DESC LIMIT 1",
    )
    .bind(room_id)
    .fetch_optional(&state.db)
    .await?;
    let team_name: Option<String> = match room.team_id {
        Some(t) => sqlx::query_scalar("SELECT name FROM rooms WHERE id = ?").bind(t).fetch_optional(&state.db).await?.flatten(),
        None => None,
    };
    // Discussion : nom du salon d'origine (pour un message direct, ses participants).
    let parent_name: Option<String> = match room.parent_id {
        Some(p) => sqlx::query_scalar(
            "SELECT COALESCE(r.name, (SELECT GROUP_CONCAT(u.display_name ORDER BY u.display_name SEPARATOR ', ')
               FROM room_members m JOIN users u ON u.id = m.user_id WHERE m.room_id = r.id AND m.user_id <> ?))
             FROM rooms r WHERE r.id = ?",
        )
        .bind(user_id)
        .bind(p)
        .fetch_optional(&state.db)
        .await?
        .flatten(),
        None => None,
    };
    let member_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM room_members WHERE room_id = ?")
        .bind(room_id)
        .fetch_one(&state.db)
        .await?;

    // Message direct : dmUser pour une conversation à deux, dmUsers pour toutes.
    let mut dm_user = Value::Null;
    let mut dm_users = Vec::new();
    let mut name = room.title.clone().or_else(|| room.name.clone()).map(Value::String).unwrap_or(Value::Null);
    if room.kind == "dm" {
        let mut others: Vec<UserRow> = sqlx::query_as(&format!(
            "SELECT {} FROM room_members rm JOIN users u ON u.id = rm.user_id
             WHERE rm.room_id = ? AND rm.user_id <> ? ORDER BY u.display_name",
            USER_COLS.split(", ").map(|c| format!("u.{c}")).collect::<Vec<_>>().join(", ")
        ))
        .bind(room_id)
        .bind(user_id)
        .fetch_all(&state.db)
        .await?;
        // Conversation avec soi-même.
        if others.is_empty() {
            others.extend(get_user(state, user_id).await?);
        }
        name = Value::String(others.iter().map(|o| o.display_name.as_str()).collect::<Vec<_>>().join(", "));
        for o in &others {
            dm_users.push(public_user(state, o).await);
        }
        if let [only] = dm_users.as_slice() {
            dm_user = only.clone();
        }
    }

    Ok(Some(json!({
        "id": room.id,
        "type": room.kind,
        "name": name,
        "topic": room.topic,
        "createdBy": room.created_by,
        "role": member.role,
        "readOnly": room.read_only,
        "archived": room.archived,
        "isTeam": room.is_team,
        "parentId": room.parent_id,
        "retentionDays": room.retention_days,
        "parentName": parent_name,
        "teamId": room.team_id,
        "teamName": team_name,
        "autoJoin": room.auto_join,
        "lastReadId": member.last_read_id,
        "markedUnread": member.marked_unread,
        "notify": member.notify,
        "favorite": member.favorite,
        "lastMessage": last_message.map(|(body, author, files)| json!({ "body": body, "author": author, "hasFiles": files })),
        "unread": unread,
        "mentions": mentions,
        "lastMessageAt": last.unwrap_or(room.created_at),
        "memberCount": member_count,
        "dmUser": dm_user,
        "dmUsers": dm_users,
    })))
}

pub async fn rooms_for_user(state: &AppState, user_id: i64) -> AppResult<Vec<Value>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT room_id FROM room_members WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(r) = room_for_user(state, id, user_id).await? {
            out.push(r);
        }
    }
    Ok(out)
}

#[derive(sqlx::FromRow, Clone)]
pub struct MessageRow {
    pub id: i64,
    pub room_id: i64,
    pub user_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub body: String,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    pub quoted_id: Option<i64>,
    pub pinned_at: Option<i64>,
    pub pinned_by: Option<i64>,
    /// Message publié par un webhook : nom affiché (pas d'utilisateur).
    pub bot_name: Option<String>,
    /// Message qui annonce une discussion.
    pub discussion_id: Option<i64>,
    /// Message qui annonce un appel vidéo (nom de la salle Jitsi).
    pub call_room: Option<String>,
}

pub const MESSAGE_COLS: &str = "id, room_id, user_id, parent_id, body, created_at, edited_at, quoted_id, pinned_at, pinned_by, bot_name, discussion_id, call_room";
/// Mêmes colonnes, préfixées par l'alias `m`.
pub const MESSAGE_COLS_M: &str =
    "m.id, m.room_id, m.user_id, m.parent_id, m.body, m.created_at, m.edited_at, m.quoted_id, m.pinned_at, m.pinned_by, m.bot_name, m.discussion_id, m.call_room";

pub async fn get_message(state: &AppState, id: i64) -> AppResult<Option<MessageRow>> {
    Ok(sqlx::query_as(&format!("SELECT {MESSAGE_COLS} FROM messages WHERE id = ?"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?)
}

#[derive(sqlx::FromRow)]
pub struct AttachmentRow {
    pub id: i64,
    pub message_id: Option<i64>,
    pub filename: String,
    pub mime: String,
    pub size: i64,
}

/// Lien de fichier signé, valable de 1 à 2 jours (arrondi au jour pour le cache).
/// Dans le navigateur, la session suffit ensuite (si la personne est toujours membre du salon) ;
/// la signature sert aux applications et aux outils reliés par webhook.
pub fn file_url(state: &AppState, id: i64, filename: &str) -> String {
    let day = 86_400;
    let now = crate::state::now_ms() / 1000;
    let exp = (now / day + 2) * day;
    format!("/api/files/{id}/{}?exp={exp}&sig={}", percent_encode(filename), sign_file(state, id, exp))
}

pub fn sign_file(state: &AppState, id: i64, exp: i64) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&state.file_key).expect("clé HMAC");
    mac.update(format!("{id}:{exp}").as_bytes());
    hex::encode(&mac.finalize().into_bytes()[..16])
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn attachment_json(state: &AppState, a: &AttachmentRow) -> Value {
    json!({
        "id": a.id,
        "filename": a.filename,
        "mime": a.mime,
        "size": a.size,
        "url": file_url(state, a.id, &a.filename),
    })
}

/// Transforme des messages en objets API : auteur, réactions, fichiers, résumé du fil.
pub async fn hydrate_messages(state: &AppState, rows: &[MessageRow]) -> AppResult<Vec<Value>> {
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let marks = placeholders(ids.len());

    // Réactions : emoji -> liste d'utilisateurs, dans l'ordre d'ajout.
    let reaction_rows: Vec<(i64, String, i64)> = bind_all(
        sqlx::query_as(&format!("SELECT message_id, CONVERT(emoji USING utf8mb4), user_id FROM reactions WHERE message_id IN ({marks}) ORDER BY id")),
        &ids,
    )
    .fetch_all(&state.db)
    .await?;
    let mut reactions: HashMap<i64, Vec<(String, Vec<i64>)>> = HashMap::new();
    for (mid, emoji, uid) in reaction_rows {
        let list = reactions.entry(mid).or_default();
        match list.iter_mut().find(|(e, _)| *e == emoji) {
            Some((_, users)) => users.push(uid),
            None => list.push((emoji, vec![uid])),
        }
    }

    let attachment_rows: Vec<AttachmentRow> = bind_all(
        sqlx::query_as(&format!(
            "SELECT id, message_id, filename, mime, size FROM attachments WHERE message_id IN ({marks}) ORDER BY id"
        )),
        &ids,
    )
    .fetch_all(&state.db)
    .await?;
    let mut attachments: HashMap<i64, Vec<Value>> = HashMap::new();
    for a in &attachment_rows {
        if let Some(mid) = a.message_id {
            attachments.entry(mid).or_default().push(attachment_json(state, a));
        }
    }

    let thread_rows: Vec<(i64, i64, Option<i64>)> = bind_all(
        sqlx::query_as(&format!(
            "SELECT parent_id, COUNT(*), MAX(created_at) FROM messages WHERE parent_id IN ({marks}) GROUP BY parent_id"
        )),
        &ids,
    )
    .fetch_all(&state.db)
    .await?;
    let participant_rows: Vec<(i64, i64)> = bind_all(
        sqlx::query_as(&format!(
            "SELECT parent_id, user_id FROM messages WHERE parent_id IN ({marks}) AND user_id IS NOT NULL
             GROUP BY parent_id, user_id ORDER BY MIN(id)"
        )),
        &ids,
    )
    .fetch_all(&state.db)
    .await?;
    let mut participants: HashMap<i64, Vec<i64>> = HashMap::new();
    for (pid, uid) in participant_rows {
        let list = participants.entry(pid).or_default();
        if list.len() < 5 {
            list.push(uid);
        }
    }
    let threads: HashMap<i64, Value> = thread_rows
        .into_iter()
        .map(|(pid, n, last)| {
            (pid, json!({ "count": n, "lastAt": last, "userIds": participants.remove(&pid).unwrap_or_default() }))
        })
        .collect();

    // Messages cités : seulement s'ils sont dans le même salon (pas de fuite entre salons).
    let quoted_ids: Vec<i64> = rows.iter().filter_map(|r| r.quoted_id).collect();
    let quoted: Vec<MessageRow> = if quoted_ids.is_empty() {
        Vec::new()
    } else {
        bind_all(
            sqlx::query_as(&format!("SELECT {MESSAGE_COLS} FROM messages WHERE id IN ({})", placeholders(quoted_ids.len()))),
            &quoted_ids,
        )
        .fetch_all(&state.db)
        .await?
    };

    let mut user_ids: Vec<i64> = rows.iter().chain(quoted.iter()).filter_map(|r| r.user_id).collect();
    user_ids.sort_unstable();
    user_ids.dedup();
    let mut users: HashMap<i64, Value> = HashMap::new();
    if !user_ids.is_empty() {
        let found: Vec<(i64, String, String, bool)> = bind_all(
            sqlx::query_as(&format!(
                "SELECT id, username, display_name, bot FROM users WHERE id IN ({})",
                placeholders(user_ids.len())
            )),
            &user_ids,
        )
        .fetch_all(&state.db)
        .await?;
        for (id, username, display_name, bot) in found {
            let mut u = json!({ "id": id, "username": username, "displayName": display_name });
            if bot {
                u["bot"] = json!(true);
            }
            users.insert(id, u);
        }
    }

    let mut polls = crate::routes::polls::for_messages(state, &ids).await?;

    // Cartes de discussion : nom, nombre de messages, dernière activité.
    let disc_ids: Vec<i64> = rows.iter().filter_map(|r| r.discussion_id).collect();
    let mut discussions: HashMap<i64, Value> = HashMap::new();
    if !disc_ids.is_empty() {
        let found: Vec<(i64, Option<String>, i64, Option<i64>)> = bind_all(
            sqlx::query_as(&format!(
                "SELECT r.id, r.title, (SELECT COUNT(*) FROM messages m WHERE m.room_id = r.id),
                        (SELECT MAX(m.created_at) FROM messages m WHERE m.room_id = r.id)
                 FROM rooms r WHERE r.id IN ({})",
                placeholders(disc_ids.len())
            )),
            &disc_ids,
        )
        .fetch_all(&state.db)
        .await?;
        for (id, title, count, last) in found {
            discussions.insert(id, json!({ "id": id, "name": title, "messageCount": count, "lastAt": last }));
        }
    }

    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "poll": polls.remove(&r.id),
                "id": r.id,
                "roomId": r.room_id,
                "parentId": r.parent_id,
                "body": r.body,
                "createdAt": r.created_at,
                "editedAt": r.edited_at,
                "user": author(r, &users),
                "reactions": reactions.remove(&r.id).unwrap_or_default().into_iter()
                    .map(|(emoji, user_ids)| json!({ "emoji": emoji, "userIds": user_ids }))
                    .collect::<Vec<_>>(),
                "attachments": attachments.remove(&r.id).unwrap_or_default(),
                "thread": threads.get(&r.id).cloned(),
                "quote": r.quoted_id
                    .and_then(|qid| quoted.iter().find(|q| q.id == qid && q.room_id == r.room_id))
                    .map(|q| json!({
                        "id": q.id,
                        "parentId": q.parent_id,
                        "body": q.body.chars().take(300).collect::<String>(),
                        "createdAt": q.created_at,
                        "user": author(q, &users),
                    })),
                "pinnedAt": r.pinned_at,
                "pinnedBy": r.pinned_by,
                "discussion": r.discussion_id.and_then(|d| discussions.get(&d).cloned()),
                "call": r.call_room.as_ref().map(|c| json!({ "messageId": r.id, "audio": c.ends_with("#audio") })),
            })
        })
        .collect())
}

/// Auteur affiché : l'utilisateur, ou le webhook qui a publié le message.
fn author(r: &MessageRow, users: &HashMap<i64, Value>) -> Option<Value> {
    match (&r.user_id, &r.bot_name) {
        (Some(id), _) => users.get(id).cloned(),
        (None, Some(name)) => Some(json!({ "id": 0, "username": "webhook", "displayName": name, "bot": true })),
        _ => None,
    }
}

pub async fn hydrate_message(state: &AppState, id: i64) -> AppResult<Option<Value>> {
    let Some(row) = get_message(state, id).await? else { return Ok(None) };
    Ok(hydrate_messages(state, &[row]).await?.pop())
}
