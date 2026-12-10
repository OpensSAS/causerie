//! Salons : canaux publics et privés, messages directs, membres, lu / non lu.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{add_member, can_manage, can_moderate, ok, parse, push_room_state, require_member, trimmed, ROOM_NAME_RE};
use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    fail,
    model::{get_message, get_room, public_user, room_for_user, rooms_for_user, UserRow, USER_COLS},
    realtime::room_member_ids,
    routes::files::remove_stored_files,
    state::{now_ms, AppState},
};

fn clean_room_name(name: &str) -> AppResult<String> {
    let name = trimmed(name, 40, "Nom")?.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-");
    if !ROOM_NAME_RE.is_match(&name) {
        fail!(bad_request, "Nom invalide (lettres, chiffres, . _ -)");
    }
    Ok(name)
}

async fn name_taken(state: &AppState, name: &str, except: Option<i64>) -> AppResult<bool> {
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE name = ? AND id <> ?")
        .bind(name)
        .bind(except.unwrap_or(0))
        .fetch_optional(&state.db)
        .await?;
    Ok(id.is_some())
}

async fn view(state: &AppState, room_id: i64, user_id: i64) -> AppResult<Value> {
    room_for_user(state, room_id, user_id).await?.ok_or_else(|| AppError::not_found("Salon introuvable"))
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "rooms": rooms_for_user(&state, user.id).await? })))
}

pub async fn browse(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    // Les invités ne parcourent pas l'annuaire des canaux.
    if user.is_guest() || !super::roles::has(&user, "browse-directory") {
        return Ok(Json(json!({ "rooms": [] })));
    }
    let rows: Vec<(i64, String, String, i64, i64, bool, Option<String>)> = sqlx::query_as(
        "SELECT r.id, r.name, r.topic,
                (SELECT COUNT(*) FROM room_members m WHERE m.room_id = r.id),
                (SELECT COUNT(*) FROM room_members m WHERE m.room_id = r.id AND m.user_id = ?),
                r.is_team, t.name
         FROM rooms r LEFT JOIN rooms t ON t.id = r.team_id WHERE r.type = 'public' AND r.parent_id IS NULL ORDER BY r.name",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let rooms: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, topic, members, joined, is_team, team)| {
            json!({ "id": id, "name": name, "topic": topic, "memberCount": members, "joined": joined > 0,
                    "isTeam": is_team, "teamName": team })
        })
        .collect();
    Ok(Json(json!({ "rooms": rooms })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRoom {
    #[serde(default)]
    name: String,
    #[serde(default)]
    topic: String,
    #[serde(default = "default_type", rename = "type")]
    kind: String,
    #[serde(default)]
    member_ids: Vec<i64>,
    /// Créer une équipe (son canal principal).
    #[serde(default)]
    team: bool,
    /// Créer le canal dans cette équipe.
    #[serde(default)]
    team_id: Option<i64>,
    /// Canal d'équipe rejoint automatiquement par ses membres (propriétaires de l'équipe).
    #[serde(default)]
    auto_join: bool,
}

fn default_type() -> String {
    "public".into()
}

pub async fn create(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Response> {
    let input: NewRoom = parse(&body)?;
    if user.is_guest() {
        fail!(forbidden, "Action réservée aux membres (pas aux invités)");
    }
    if input.kind != "public" && input.kind != "private" {
        fail!(bad_request, "Type de salon invalide");
    }
    super::roles::require(&user, if input.team { "create-team" } else if input.kind == "public" { "create-channel" } else { "create-private" })?;
    let name = clean_room_name(&input.name)?;
    if name_taken(&state, &name, None).await? {
        fail!(conflict, "Un salon porte déjà ce nom");
    }
    let topic = trimmed(&input.topic, 250, "Sujet")?;
    let mut auto_join = false;
    let mut team_members = Vec::new();
    if let Some(team_id) = input.team_id {
        if input.team {
            fail!(bad_request, "Une équipe ne se crée pas dans une autre équipe");
        }
        let (team, member) = require_member(&state, team_id, user.id).await?;
        if !team.is_team {
            fail!(bad_request, "Ce salon n'est pas une équipe");
        }
        auto_join = input.auto_join && can_manage(&user, &team, &member);
        if auto_join {
            team_members = sqlx::query_scalar("SELECT user_id FROM room_members WHERE room_id = ?")
                .bind(team_id)
                .fetch_all(&state.db)
                .await?;
        }
    }

    let mut tx = state.db.begin().await?;
    let room_id = sqlx::query(
        "INSERT INTO rooms (type, name, topic, created_by, created_at, is_team, team_id, auto_join) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
        .bind(&input.kind)
        .bind(&name)
        .bind(&topic)
        .bind(user.id)
        .bind(now_ms())
        .bind(input.team)
        .bind(input.team_id)
        .bind(auto_join)
        .execute(&mut *tx)
        .await?
        .last_insert_id() as i64;
    add_member(&mut tx, room_id, user.id, "owner").await?;
    for uid in input.member_ids.iter().take(500) {
        let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id = ? AND disabled = FALSE")
            .bind(uid)
            .fetch_optional(&mut *tx)
            .await?;
        if exists.is_some() {
            add_member(&mut tx, room_id, *uid, "member").await?;
        }
    }
    for uid in team_members {
        add_member(&mut tx, room_id, uid, "member").await?;
    }
    tx.commit().await?;

    push_room_state(&state, room_id, None).await;
    Ok((StatusCode::CREATED, Json(json!({ "room": view(&state, room_id, user.id).await? }))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenDm {
    /// Message direct à deux.
    user_id: Option<i64>,
    /// Message direct à plusieurs (sans compter soi-même).
    #[serde(default)]
    user_ids: Vec<i64>,
}

/// Participants au plus, soi compris.
const MAX_DM_MEMBERS: usize = 10;

/// Ouvre (ou retrouve) la conversation privée entre soi et une ou plusieurs personnes.
/// Les mêmes participants retrouvent toujours la même conversation.
pub async fn open_dm(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: OpenDm = parse(&body)?;
    super::roles::require(&user, "start-dm")?;
    let mut ids: Vec<i64> = input.user_ids.into_iter().chain(input.user_id).chain([user.id]).collect();
    ids.sort_unstable();
    ids.dedup();
    // Un invité n'écrit qu'aux personnes des canaux où il se trouve.
    if user.is_guest() {
        for other in ids.iter().filter(|i| **i != user.id) {
            let shared: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM room_members a JOIN room_members b ON b.room_id = a.room_id
                 JOIN rooms r ON r.id = a.room_id WHERE a.user_id = ? AND b.user_id = ? AND r.type <> 'dm')",
            )
            .bind(user.id)
            .bind(other)
            .fetch_one(&state.db)
            .await?;
            if !shared {
                fail!(forbidden, "Un invité n'écrit qu'aux membres de ses canaux");
            }
        }
    }
    if ids.len() > MAX_DM_MEMBERS {
        fail!(bad_request, "{} participants au plus", MAX_DM_MEMBERS);
    }
    let sql_users = format!(
        "SELECT COUNT(*) FROM users WHERE disabled = FALSE AND id IN ({})",
        crate::model::placeholders(ids.len())
    );
    let mut q = sqlx::query_scalar(&sql_users);
    for id in &ids {
        q = q.bind(id);
    }
    let found: i64 = q.fetch_one(&state.db).await?;
    if found as usize != ids.len() {
        fail!(not_found, "Utilisateur introuvable");
    }
    // Conversation avec soi-même : la clé garde la forme « id:id ».
    let key = if ids.len() == 1 {
        format!("{0}:{0}", user.id)
    } else {
        ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(":")
    };

    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE dm_key = ?")
        .bind(&key)
        .fetch_optional(&state.db)
        .await?;
    let room_id = match existing {
        Some(id) => {
            let mut conn = state.db.acquire().await?;
            add_member(&mut conn, id, user.id, "member").await?;
            id
        }
        None => {
            let mut tx = state.db.begin().await?;
            let id = sqlx::query("INSERT INTO rooms (type, dm_key, created_by, created_at) VALUES ('dm', ?, ?, ?)")
                .bind(&key)
                .bind(user.id)
                .bind(now_ms())
                .execute(&mut *tx)
                .await?
                .last_insert_id() as i64;
            for uid in &ids {
                add_member(&mut tx, id, *uid, "member").await?;
            }
            tx.commit().await?;
            push_room_state(&state, id, None).await;
            id
        }
    };
    Ok(Json(json!({ "room": view(&state, room_id, user.id).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRoom {
    name: Option<String>,
    topic: Option<String>,
    read_only: Option<bool>,
    archived: Option<bool>,
    /// Rétention (administrateurs) : jours ; 0 garde tout ; -1 revient à la règle générale.
    retention_days: Option<i32>,
}

pub async fn update(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateRoom = parse(&body)?;
    let (room, member) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" || !can_moderate(&user, &room, &member) {
        fail!(forbidden, "Seuls le propriétaire, les modérateurs et les admins peuvent modifier ce salon");
    }
    let manager = can_manage(&user, &room, &member);
    if (input.name.is_some() || input.read_only.is_some() || input.archived.is_some()) && !manager {
        fail!(forbidden, "Seuls le propriétaire et les admins peuvent renommer, archiver ou passer en annonces");
    }
    if let Some(days) = input.retention_days {
        if user.role != "admin" {
            fail!(forbidden, "Seuls les administrateurs règlent la conservation des messages");
        }
        if !(-1..=36_500).contains(&days) {
            fail!(bad_request, "Durée invalide");
        }
        let v = if days < 0 { None } else { Some(days) };
        sqlx::query("UPDATE rooms SET retention_days = ? WHERE id = ?").bind(v).bind(id).execute(&state.db).await?;
    }
    if let Some(v) = input.read_only {
        sqlx::query("UPDATE rooms SET read_only = ? WHERE id = ?").bind(v).bind(id).execute(&state.db).await?;
    }
    if let Some(v) = input.archived {
        sqlx::query("UPDATE rooms SET archived = ? WHERE id = ?").bind(v).bind(id).execute(&state.db).await?;
    }
    if let Some(name) = input.name {
        let name = clean_room_name(&name)?;
        if name_taken(&state, &name, Some(id)).await? {
            fail!(conflict, "Un salon porte déjà ce nom");
        }
        sqlx::query("UPDATE rooms SET name = ? WHERE id = ?").bind(name).bind(id).execute(&state.db).await?;
    }
    if let Some(topic) = input.topic {
        let topic = trimmed(&topic, 250, "Sujet")?;
        sqlx::query("UPDATE rooms SET topic = ? WHERE id = ?").bind(topic).bind(id).execute(&state.db).await?;
    }
    push_room_state(&state, id, None).await;
    Ok(Json(json!({ "room": view(&state, id, user.id).await? })))
}

pub async fn remove(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let (room, member) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" || !can_manage(&user, &room, &member) {
        fail!(forbidden, "Suppression non autorisée");
    }
    let members = room_member_ids(&state, id).await;
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT a.stored_name FROM attachments a JOIN messages m ON m.id = a.message_id WHERE m.room_id = ?",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    sqlx::query("DELETE FROM rooms WHERE id = ?").bind(id).execute(&state.db).await?;
    remove_stored_files(&state, files).await;
    state.hub.send_to_users(&members, &json!({ "type": "room.removed", "roomId": id })).await;
    Ok(ok())
}

pub async fn join(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    if user.is_guest() {
        fail!(forbidden, "Action réservée aux membres (pas aux invités)");
    }
    let room = get_room(&state, id).await?;
    if !room.as_ref().is_some_and(|r| r.kind == "public") {
        fail!(not_found, "Salon introuvable");
    }
    // Discussion publique : ouverte aux membres du salon d'origine.
    if let Some(parent) = room.as_ref().and_then(|r| r.parent_id) {
        require_member(&state, parent, user.id).await?;
    }
    let mut conn = state.db.acquire().await?;
    add_member(&mut conn, id, user.id, "member").await?;
    drop(conn);
    push_room_state(&state, id, None).await;
    if room.is_some_and(|r| r.is_team) {
        super::teams::join_auto(&state, id, user.id).await?;
    }
    Ok(Json(json!({ "room": view(&state, id, user.id).await? })))
}

pub async fn leave(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let (room, _) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" {
        fail!(bad_request, "Impossible de quitter une conversation privée");
    }
    sqlx::query("DELETE FROM room_members WHERE room_id = ? AND user_id = ?")
        .bind(id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    state.hub.send_to_user(user.id, &json!({ "type": "room.removed", "roomId": id })).await;
    push_room_state(&state, id, None).await;
    Ok(ok())
}

pub async fn members(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    require_member(&state, id, user.id).await?;
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(flatten)]
        user: UserRow,
        member_role: String,
    }
    let cols = USER_COLS.split(", ").map(|c| format!("u.{c}")).collect::<Vec<_>>().join(", ");
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT {cols}, rm.role AS member_role FROM room_members rm JOIN users u ON u.id = rm.user_id
         WHERE rm.room_id = ? ORDER BY u.display_name"
    ))
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut v = public_user(&state, &r.user).await;
        v["memberRole"] = json!(r.member_role);
        out.push(v);
    }
    Ok(Json(json!({ "members": out })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddMember {
    user_id: i64,
}

pub async fn add_member_route(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: AddMember = parse(&body)?;
    if user.is_guest() {
        fail!(forbidden, "Action réservée aux membres (pas aux invités)");
    }
    let (room, _) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" {
        fail!(bad_request, "Impossible d'ajouter quelqu'un à une conversation privée");
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id = ? AND disabled = FALSE")
        .bind(input.user_id)
        .fetch_optional(&state.db)
        .await?;
    if exists.is_none() {
        fail!(not_found, "Utilisateur introuvable");
    }
    let mut conn = state.db.acquire().await?;
    add_member(&mut conn, id, input.user_id, "member").await?;
    drop(conn);
    push_room_state(&state, id, None).await;
    if room.is_team {
        super::teams::join_auto(&state, id, input.user_id).await?;
    }
    Ok(ok())
}

pub async fn remove_member(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, user_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    let (room, member) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" || !can_moderate(&user, &room, &member) {
        fail!(forbidden, "Action non autorisée");
    }
    // Un modérateur ne retire ni un propriétaire ni un autre modérateur.
    let target: Option<String> = sqlx::query_scalar("SELECT role FROM room_members WHERE room_id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .fetch_optional(&state.db)
        .await?;
    if target.as_deref().is_some_and(|r| r != "member") && !can_manage(&user, &room, &member) {
        fail!(forbidden, "Seul le propriétaire peut retirer un propriétaire ou un modérateur");
    }
    if target.as_deref() == Some("owner") && owner_count(&state, id).await? <= 1 {
        fail!(bad_request, "Le salon doit garder au moins un propriétaire");
    }
    sqlx::query("DELETE FROM room_members WHERE room_id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(&state.db)
        .await?;
    state.hub.send_to_user(user_id, &json!({ "type": "room.removed", "roomId": id })).await;
    push_room_state(&state, id, None).await;
    Ok(ok())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkRead {
    up_to: Option<i64>,
}

pub async fn mark_read(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: MarkRead = parse(&body)?;
    require_member(&state, id, user.id).await?;
    let latest: i64 = sqlx::query_scalar("SELECT CAST(COALESCE(MAX(id), 0) AS SIGNED) FROM messages WHERE room_id = ?")
        .bind(id)
        .fetch_one(&state.db)
        .await?;
    let up_to = input.up_to.map(|u| u.min(latest)).unwrap_or(latest);
    sqlx::query(
        "UPDATE room_members SET last_read_id = GREATEST(last_read_id, ?), seen_id = GREATEST(seen_id, ?), marked_unread = FALSE
         WHERE room_id = ? AND user_id = ?",
    )
    .bind(up_to)
    .bind(up_to)
    .bind(id)
    .bind(user.id)
    .execute(&state.db)
    .await?;
    push_room_state(&state, id, Some(vec![user.id])).await;
    push_receipt(&state, id, user.id).await;
    Ok(Json(json!({ "room": view(&state, id, user.id).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkUnread {
    from_message_id: Option<i64>,
}

/// Marque le salon comme non lu, à partir d'un message précis ou simplement avec un indicateur.
pub async fn mark_unread(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: MarkUnread = parse(&body)?;
    require_member(&state, id, user.id).await?;
    match input.from_message_id {
        Some(mid) => {
            let msg = get_message(&state, mid).await?.filter(|m| m.room_id == id);
            let Some(msg) = msg else { fail!(not_found, "Message introuvable") };
            let from = msg.parent_id.unwrap_or(msg.id);
            sqlx::query("UPDATE room_members SET last_read_id = ?, marked_unread = TRUE WHERE room_id = ? AND user_id = ?")
                .bind(from - 1)
                .bind(id)
                .bind(user.id)
                .execute(&state.db)
                .await?;
        }
        None => {
            sqlx::query("UPDATE room_members SET marked_unread = TRUE WHERE room_id = ? AND user_id = ?")
                .bind(id)
                .bind(user.id)
                .execute(&state.db)
                .await?;
        }
    }
    push_room_state(&state, id, Some(vec![user.id])).await;
    Ok(Json(json!({ "room": view(&state, id, user.id).await? })))
}

#[derive(Deserialize)]
pub struct NotifyInput {
    notify: String,
}

/// Réglage des notifications du salon pour soi : default | all | mentions | none.
pub async fn set_notify(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: NotifyInput = parse(&body)?;
    if !matches!(input.notify.as_str(), "default" | "all" | "mentions" | "none") {
        fail!(bad_request, "Réglage de notification inconnu");
    }
    require_member(&state, id, user.id).await?;
    sqlx::query("UPDATE room_members SET notify = ? WHERE room_id = ? AND user_id = ?")
        .bind(&input.notify)
        .bind(id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    push_room_state(&state, id, Some(vec![user.id])).await;
    let room = room_for_user(&state, id, user.id).await?;
    Ok(Json(json!({ "room": room })))
}

#[derive(Deserialize)]
pub struct FavoriteInput {
    favorite: bool,
}

/// Mettre une conversation en favori (ou l'en retirer), pour soi seul.
pub async fn set_favorite(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: FavoriteInput = parse(&body)?;
    require_member(&state, id, user.id).await?;
    sqlx::query("UPDATE room_members SET favorite = ? WHERE room_id = ? AND user_id = ?")
        .bind(input.favorite)
        .bind(id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    push_room_state(&state, id, Some(vec![user.id])).await;
    let room = room_for_user(&state, id, user.id).await?;
    Ok(Json(json!({ "room": room })))
}

async fn owner_count(state: &AppState, room_id: i64) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM room_members WHERE room_id = ? AND role = 'owner'")
        .bind(room_id)
        .fetch_one(&state.db)
        .await?)
}

#[derive(Deserialize)]
pub struct SetRole {
    role: String,
}

/// POST /api/rooms/{id}/members/{userId}/role {role: owner | moderator | member}
pub async fn set_role(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, user_id)): Path<(i64, i64)>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let input: SetRole = parse(&body)?;
    if !matches!(input.role.as_str(), "owner" | "moderator" | "member") {
        fail!(bad_request, "Rôle inconnu");
    }
    let (room, member) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" || !can_manage(&user, &room, &member) {
        fail!(forbidden, "Seuls le propriétaire et les admins nomment les modérateurs");
    }
    let current: Option<String> = sqlx::query_scalar("SELECT role FROM room_members WHERE room_id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .fetch_optional(&state.db)
        .await?;
    let Some(current) = current else { fail!(not_found, "Cette personne n'est pas membre du salon") };
    if current == "owner" && input.role != "owner" && owner_count(&state, id).await? <= 1 {
        fail!(bad_request, "Le salon doit garder au moins un propriétaire");
    }
    sqlx::query("UPDATE room_members SET role = ? WHERE room_id = ? AND user_id = ?")
        .bind(&input.role)
        .bind(id)
        .bind(user_id)
        .execute(&state.db)
        .await?;
    push_room_state(&state, id, None).await;
    Ok(ok())
}

/* Accusés de lecture ------------------------------------------------- */

/// Condition SQL : ce membre partage ses accusés de lecture (option activée par défaut).
const SHARES_RECEIPTS: &str = "u.prefs NOT LIKE '%\"readReceipts\":false%'";

async fn shares_receipts(state: &AppState, user_id: i64) -> bool {
    sqlx::query_scalar::<_, i64>(&format!("SELECT u.id FROM users u WHERE u.id = ? AND {SHARES_RECEIPTS}"))
        .bind(user_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .is_some()
}

/// Membres du salon qui partagent leurs accusés (eux seuls voient ceux des autres).
async fn receipt_members(state: &AppState, room_id: i64) -> Vec<(i64, i64)> {
    sqlx::query_as(&format!(
        "SELECT rm.user_id, rm.seen_id FROM room_members rm JOIN users u ON u.id = rm.user_id
         WHERE rm.room_id = ? AND {SHARES_RECEIPTS}"
    ))
    .bind(room_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
}

/// Prévient les autres membres (qui partagent aussi leurs accusés) qu'un membre a lu plus loin.
async fn push_receipt(state: &AppState, room_id: i64, user_id: i64) {
    let members = receipt_members(state, room_id).await;
    let Some((_, seen)) = members.iter().find(|(u, _)| *u == user_id) else { return };
    let others: Vec<i64> = members.iter().map(|(u, _)| *u).filter(|u| *u != user_id).collect();
    state
        .hub
        .send_to_users(&others, &json!({ "type": "receipt", "roomId": room_id, "userId": user_id, "seenId": seen }))
        .await;
}

/// Après changement de l'option : les salons de cette personne rechargent leurs accusés.
pub async fn push_receipts_for_user(state: &AppState, user_id: i64) {
    let rooms: Vec<i64> = sqlx::query_scalar("SELECT room_id FROM room_members WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    for room_id in rooms {
        let ids = room_member_ids(state, room_id).await;
        state.hub.send_to_users(&ids, &json!({ "type": "receipts.changed", "roomId": room_id })).await;
    }
}

/// GET /api/rooms/{id}/receipts : jusqu'où chaque autre membre a lu.
pub async fn receipts(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    require_member(&state, id, user.id).await?;
    if !shares_receipts(&state, user.id).await {
        return Ok(Json(json!({ "receipts": [], "disabled": true })));
    }
    let list: Vec<Value> = receipt_members(&state, id)
        .await
        .into_iter()
        .filter(|(u, _)| *u != user.id)
        .map(|(u, seen)| json!({ "userId": u, "seenId": seen }))
        .collect();
    Ok(Json(json!({ "receipts": list })))
}
