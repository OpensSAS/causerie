//! Équipes, côté membres : les consulter, les inviter dans un canal.
//!
//! Une équipe est un ensemble de personnes (table `user_groups`, gérée par les administrateurs dans
//! `groups.rs`, à la main ou d'après le SSO). On l'invite dans un canal : ses membres y entrent, puis y
//! entrent et en sortent avec l'équipe. On la mentionne par son identifiant (`@compta`).

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{can_moderate, groups, ok, parse, push_room_state, require_member};
use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    model::{public_user, UserRow, USER_COLS},
    state::AppState,
};

/// GET /api/teams : les équipes (un invité ne voit que les siennes).
pub async fn list(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let rows: Vec<(i64, String, Option<String>, String, i64, bool)> = sqlx::query_as(
        "SELECT g.id, g.name, g.handle, g.description,
                (SELECT COUNT(*) FROM group_members m JOIN users u ON u.id = m.user_id WHERE m.group_id = g.id AND u.disabled = FALSE),
                EXISTS(SELECT 1 FROM group_members m WHERE m.group_id = g.id AND m.user_id = ?)
         FROM user_groups g ORDER BY g.name",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    let teams: Vec<Value> = rows
        .into_iter()
        .filter(|r| r.5 || !user.is_guest())
        .map(|(id, name, handle, description, members, mine)| {
            json!({ "id": id, "name": name, "handle": handle, "description": description, "memberCount": members, "mine": mine })
        })
        .collect();
    Ok(Json(json!({ "teams": teams })))
}

/// GET /api/teams/{id} : ses membres et ses canaux visibles par l'utilisateur.
pub async fn detail(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let mine: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM group_members m WHERE m.group_id = g.id AND m.user_id = ?) FROM user_groups g WHERE g.id = ?",
    )
    .bind(user.id)
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(mine) = mine else { fail!(not_found, "Équipe introuvable") };
    if user.is_guest() && !mine {
        fail!(not_found, "Équipe introuvable");
    }
    let cols = USER_COLS.split(", ").map(|c| format!("u.{c}")).collect::<Vec<_>>().join(", ");
    let rows: Vec<UserRow> = sqlx::query_as(&format!(
        "SELECT {cols} FROM group_members m JOIN users u ON u.id = m.user_id
         WHERE m.group_id = ? AND u.disabled = FALSE ORDER BY u.display_name"
    ))
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let mut members = Vec::with_capacity(rows.len());
    for r in &rows {
        members.push(public_user(&state, r).await);
    }
    let rooms: Vec<(i64, String, String, String, bool, i64, bool)> = sqlx::query_as(
        "SELECT r.id, r.name, r.type, r.topic, gr.auto_join,
                (SELECT COUNT(*) FROM room_members m WHERE m.room_id = r.id),
                EXISTS(SELECT 1 FROM room_members m WHERE m.room_id = r.id AND m.user_id = ?)
         FROM group_rooms gr JOIN rooms r ON r.id = gr.room_id
         WHERE gr.group_id = ? AND r.archived = FALSE ORDER BY r.name",
    )
    .bind(user.id)
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let rooms: Vec<Value> = rooms
        .into_iter()
        // Un canal privé n'apparaît qu'à ses membres, aux membres de l'équipe et aux administrateurs.
        .filter(|r| r.6 || mine || user.is_admin() || (r.2 == "public" && !user.is_guest()))
        .map(|(id, name, kind, topic, auto_join, members, joined)| {
            json!({ "id": id, "name": name, "type": kind, "topic": topic, "autoJoin": auto_join,
                    "memberCount": members, "joined": joined, "canJoin": joined || kind == "public" || mine })
        })
        .collect();
    Ok(Json(json!({ "members": members, "rooms": rooms, "mine": mine })))
}

/// GET /api/rooms/{id}/teams : les équipes invitées dans ce canal.
pub async fn of_room(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    require_member(&state, id, user.id).await?;
    let rows: Vec<(i64, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT g.id, g.name, g.handle, (SELECT COUNT(*) FROM group_members m WHERE m.group_id = g.id)
         FROM group_rooms gr JOIN user_groups g ON g.id = gr.group_id
         WHERE gr.room_id = ? AND gr.auto_join ORDER BY g.name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let teams: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, handle, members)| json!({ "id": id, "name": name, "handle": handle, "memberCount": members }))
        .collect();
    Ok(Json(json!({ "teams": teams })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    team_id: i64,
}

/// POST /api/rooms/{id}/teams : inviter une équipe. Ses membres entrent dans le canal, et suivront l'équipe.
/// Réservé à ceux qui modèrent le canal.
pub async fn invite(State(state): State<AppState>, user: AuthUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: Invite = parse(&body)?;
    let (room, member) = require_member(&state, id, user.id).await?;
    if room.kind == "dm" || room.parent_id.is_some() {
        fail!(bad_request, "Une équipe s'invite dans un canal");
    }
    if room.archived {
        fail!(bad_request, "Ce canal est archivé");
    }
    if !can_moderate(&user, &room, &member) {
        fail!(forbidden, "Seuls le propriétaire, les modérateurs et les admins invitent une équipe");
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE id = ?").bind(input.team_id).fetch_optional(&state.db).await?;
    if exists.is_none() {
        fail!(not_found, "Équipe introuvable");
    }
    sqlx::query("INSERT INTO group_rooms (group_id, room_id, auto_join) VALUES (?, ?, TRUE) ON DUPLICATE KEY UPDATE auto_join = TRUE")
        .bind(input.team_id)
        .bind(id)
        .execute(&state.db)
        .await?;
    groups::sync_group(&state, input.team_id).await?;
    push_room_state(&state, id, None).await;
    Ok(ok())
}

/// DELETE /api/rooms/{id}/teams/{team_id} : l'équipe n'est plus invitée ; ceux qu'elle seule avait fait entrer sortent.
pub async fn uninvite(State(state): State<AppState>, user: AuthUser, Path((id, team_id)): Path<(i64, i64)>) -> AppResult<Json<Value>> {
    let (room, member) = require_member(&state, id, user.id).await?;
    if !can_moderate(&user, &room, &member) {
        fail!(forbidden, "Seuls le propriétaire, les modérateurs et les admins retirent une équipe");
    }
    sqlx::query("DELETE FROM group_rooms WHERE group_id = ? AND room_id = ?").bind(team_id).bind(id).execute(&state.db).await?;
    groups::sync_group(&state, team_id).await?;
    push_room_state(&state, id, None).await;
    Ok(ok())
}
