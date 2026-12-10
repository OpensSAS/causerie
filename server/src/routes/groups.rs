//! Groupes d'utilisateurs (administration) et synchronisation avec les groupes du SSO.
//!
//! Un groupe réunit des personnes, ajoutées à la main ou d'après le SSO : à chaque connexion SSO,
//! les groupes du jeton (revendication « groups » par défaut) sont comparés au « nom SSO » des groupes.
//! Un groupe peut être lié à des canaux et à des équipes : ses membres en font partie d'office,
//! et en sont retirés quand ils ne font plus partie d'aucun groupe lié.

use std::collections::HashSet;

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{ok, parse, push_room_state, trimmed};
use crate::{
    auth::AdminUser,
    error::{AppError, AppResult},
    fail,
    state::{now_ms, AppState},
};

/// Revendication du jeton qui porte les groupes (réglable : « groups », « roles »…).
async fn sso_claim(state: &AppState) -> AppResult<String> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'groups'")
        .fetch_optional(&state.db)
        .await?;
    let v: Value = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Value::Null);
    Ok(v["ssoClaim"].as_str().filter(|c| !c.is_empty()).unwrap_or("groups").to_string())
}

/// Met à jour les canaux d'un utilisateur d'après ses groupes.
pub async fn sync_user(state: &AppState, user_id: i64) -> AppResult<()> {
    let linked: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT gr.room_id FROM group_rooms gr JOIN group_members gm ON gm.group_id = gr.group_id
         JOIN users u ON u.id = gm.user_id
         WHERE gm.user_id = ? AND u.disabled = FALSE",
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await?;
    let mut target: HashSet<i64> = linked.iter().copied().collect();
    // Équipe liée : son canal principal et ses canaux rejoints automatiquement.
    if !linked.is_empty() {
        let list = crate::model::placeholders(linked.len());
        let sql = format!("SELECT id FROM rooms WHERE auto_join AND team_id IN ({list})");
        let mut q = sqlx::query_scalar::<_, i64>(&sql).persistent(false);
        for id in &linked {
            q = q.bind(id);
        }
        target.extend(q.fetch_all(&state.db).await?);
    }

    let mut changed = Vec::new();
    for room_id in &target {
        let archived: Option<bool> = sqlx::query_scalar("SELECT archived FROM rooms WHERE id = ? AND type <> 'dm'")
            .bind(room_id)
            .fetch_optional(&state.db)
            .await?;
        if archived != Some(false) {
            continue;
        }
        let last: i64 = sqlx::query_scalar("SELECT CAST(COALESCE(MAX(id), 0) AS SIGNED) FROM messages WHERE room_id = ?")
            .bind(room_id)
            .fetch_one(&state.db)
            .await?;
        let added = sqlx::query(
            "INSERT IGNORE INTO room_members (room_id, user_id, role, last_read_id, joined_at, via_group) VALUES (?, ?, 'member', ?, ?, TRUE)",
        )
        .bind(room_id)
        .bind(user_id)
        .bind(last)
        .bind(now_ms())
        .execute(&state.db)
        .await?
        .rows_affected();
        if added > 0 {
            changed.push(*room_id);
        }
    }
    // Ajouté par un groupe, mais plus couvert par aucun : retiré.
    let via: Vec<i64> = sqlx::query_scalar("SELECT room_id FROM room_members WHERE user_id = ? AND via_group")
        .bind(user_id)
        .fetch_all(&state.db)
        .await?;
    for room_id in via.into_iter().filter(|r| !target.contains(r)) {
        sqlx::query("DELETE FROM room_members WHERE room_id = ? AND user_id = ? AND via_group")
            .bind(room_id)
            .bind(user_id)
            .execute(&state.db)
            .await?;
        state.hub.send_to_user(user_id, &json!({ "type": "room.removed", "roomId": room_id })).await;
        changed.push(room_id);
    }
    for room_id in changed {
        push_room_state(state, room_id, None).await;
    }
    Ok(())
}

async fn sync_users(state: &AppState, ids: impl IntoIterator<Item = i64>) -> AppResult<()> {
    for uid in ids {
        sync_user(state, uid).await?;
    }
    Ok(())
}

async fn group_member_ids(state: &AppState, group_id: i64) -> AppResult<Vec<i64>> {
    Ok(sqlx::query_scalar("SELECT user_id FROM group_members WHERE group_id = ?").bind(group_id).fetch_all(&state.db).await?)
}

/// Connexion SSO : groupes du jeton → groupes de Causerie. Si le jeton ne porte pas la revendication,
/// rien ne change (un fournisseur mal réglé ne vide pas les groupes de tout le monde).
pub async fn sync_sso(state: &AppState, user_id: i64, claims: &Value) -> AppResult<()> {
    let claim = sso_claim(state).await?;
    let names: Vec<String> = match &claims[claim.as_str()] {
        Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Value::String(s) => s.split([',', ' ']).filter(|x| !x.is_empty()).map(str::to_string).collect(),
        _ => {
            tracing::info!("SSO : pas de revendication « {claim} » dans le jeton, groupes inchangés");
            return Ok(());
        }
    };
    let mapped: Vec<(i64, String)> = sqlx::query_as("SELECT id, sso_name FROM user_groups WHERE sso_name IS NOT NULL")
        .fetch_all(&state.db)
        .await?;
    let wanted: HashSet<i64> =
        mapped.iter().filter(|(_, sso)| names.iter().any(|n| n.eq_ignore_ascii_case(sso))).map(|(id, _)| *id).collect();
    let current: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM group_members WHERE user_id = ? AND source = 'sso'")
        .bind(user_id)
        .fetch_all(&state.db)
        .await?;
    for gid in current.iter().filter(|g| !wanted.contains(g)) {
        sqlx::query("DELETE FROM group_members WHERE group_id = ? AND user_id = ? AND source = 'sso'")
            .bind(gid)
            .bind(user_id)
            .execute(&state.db)
            .await?;
    }
    for gid in &wanted {
        // Déjà membre « à la main » : on le reste.
        sqlx::query("INSERT IGNORE INTO group_members (group_id, user_id, source) VALUES (?, ?, 'sso')")
            .bind(gid)
            .bind(user_id)
            .execute(&state.db)
            .await?;
    }
    sync_user(state, user_id).await
}

/* ------------------------------ Administration ------------------------------ */

async fn group_json(state: &AppState, id: i64) -> AppResult<Value> {
    let (name, description, sso_name): (String, String, Option<String>) =
        sqlx::query_as("SELECT name, description, sso_name FROM user_groups WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::not_found("Groupe introuvable"))?;
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), CAST(COALESCE(SUM(source = 'sso'), 0) AS SIGNED) FROM group_members WHERE group_id = ?",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let rooms: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT r.id, r.name, r.is_team FROM group_rooms gr JOIN rooms r ON r.id = gr.room_id WHERE gr.group_id = ? ORDER BY r.name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    Ok(json!({
        "id": id, "name": name, "description": description, "ssoName": sso_name,
        "memberCount": counts.0, "ssoMemberCount": counts.1,
        "rooms": rooms.into_iter().map(|(id, name, team)| json!({ "id": id, "name": name, "isTeam": team })).collect::<Vec<_>>(),
    }))
}

/// GET /api/admin/groups
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM user_groups ORDER BY name").fetch_all(&state.db).await?;
    let mut groups = Vec::new();
    for id in ids {
        groups.push(group_json(&state, id).await?);
    }
    Ok(Json(json!({ "groups": groups, "ssoClaim": sso_claim(&state).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupInput {
    name: Option<String>,
    description: Option<String>,
    /// Chaîne vide : pas de lien avec le SSO.
    sso_name: Option<String>,
    room_ids: Option<Vec<i64>>,
}

async fn apply(state: &AppState, id: i64, input: &GroupInput) -> AppResult<()> {
    if let Some(name) = &input.name {
        let name = trimmed(name, 60, "Nom")?;
        if name.is_empty() {
            fail!(bad_request, "Nom du groupe manquant");
        }
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE name = ? AND id <> ?")
            .bind(&name)
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
        if taken.is_some() {
            fail!(conflict, "Un groupe porte déjà ce nom");
        }
        sqlx::query("UPDATE user_groups SET name = ? WHERE id = ?").bind(name).bind(id).execute(&state.db).await?;
    }
    if let Some(d) = &input.description {
        sqlx::query("UPDATE user_groups SET description = ? WHERE id = ?")
            .bind(trimmed(d, 250, "Description")?)
            .bind(id)
            .execute(&state.db)
            .await?;
    }
    if let Some(sso) = &input.sso_name {
        let sso = trimmed(sso, 190, "Nom SSO")?;
        let sso = (!sso.is_empty()).then_some(sso);
        if let Some(s) = &sso {
            let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE sso_name = ? AND id <> ?")
                .bind(s)
                .bind(id)
                .fetch_optional(&state.db)
                .await?;
            if taken.is_some() {
                fail!(conflict, "Un autre groupe est déjà lié à ce groupe SSO");
            }
        }
        let old: Option<String> = sqlx::query_scalar("SELECT sso_name FROM user_groups WHERE id = ?").bind(id).fetch_one(&state.db).await?;
        sqlx::query("UPDATE user_groups SET sso_name = ? WHERE id = ?").bind(&sso).bind(id).execute(&state.db).await?;
        // Lien SSO changé : les membres venus du SSO seront recalculés à leur prochaine connexion.
        if old != sso {
            sqlx::query("DELETE FROM group_members WHERE group_id = ? AND source = 'sso'").bind(id).execute(&state.db).await?;
        }
    }
    if let Some(room_ids) = &input.room_ids {
        if room_ids.len() > 200 {
            fail!(bad_request, "200 canaux au plus");
        }
        let mut tx = state.db.begin().await?;
        sqlx::query("DELETE FROM group_rooms WHERE group_id = ?").bind(id).execute(&mut *tx).await?;
        for rid in room_ids {
            sqlx::query("INSERT IGNORE INTO group_rooms (group_id, room_id) SELECT ?, id FROM rooms WHERE id = ? AND type <> 'dm'")
                .bind(id)
                .bind(rid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// POST /api/admin/groups
pub async fn create(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: GroupInput = parse(&body)?;
    let name = trimmed(input.name.as_deref().unwrap_or(""), 60, "Nom")?;
    if name.is_empty() {
        fail!(bad_request, "Nom du groupe manquant");
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE name = ?").bind(&name).fetch_optional(&state.db).await?;
    if exists.is_some() {
        fail!(conflict, "Un groupe porte déjà ce nom");
    }
    let id = sqlx::query("INSERT INTO user_groups (name, created_at) VALUES (?, ?)")
        .bind(&name)
        .bind(now_ms())
        .execute(&state.db)
        .await?
        .last_insert_id() as i64;
    if let Err(e) = apply(&state, id, &input).await {
        sqlx::query("DELETE FROM user_groups WHERE id = ?").bind(id).execute(&state.db).await?;
        return Err(e);
    }
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

/// PATCH /api/admin/groups/{id}
pub async fn update(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: GroupInput = parse(&body)?;
    let before = group_member_ids(&state, id).await?;
    group_json(&state, id).await?;
    apply(&state, id, &input).await?;
    sync_users(&state, before).await?;
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

/// DELETE /api/admin/groups/{id} : les membres quittent les canaux que seul ce groupe leur ouvrait.
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let members = group_member_ids(&state, id).await?;
    sqlx::query("DELETE FROM user_groups WHERE id = ?").bind(id).execute(&state.db).await?;
    sync_users(&state, members).await?;
    Ok(ok())
}

/// GET /api/admin/groups/{id}/members
pub async fn members(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, gm.source FROM group_members gm JOIN users u ON u.id = gm.user_id
         WHERE gm.group_id = ? ORDER BY u.display_name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let members: Vec<Value> = rows
        .into_iter()
        .map(|(id, username, display, source)| json!({ "id": id, "username": username, "displayName": display, "source": source }))
        .collect();
    Ok(Json(json!({ "members": members })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberInput {
    user_ids: Vec<i64>,
}

/// POST /api/admin/groups/{id}/members
pub async fn add_members(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: MemberInput = parse(&body)?;
    group_json(&state, id).await?;
    for uid in input.user_ids.iter().take(1000) {
        // Ajouté à la main : prend le pas sur le SSO (n'est plus retiré à la connexion).
        sqlx::query(
            "INSERT INTO group_members (group_id, user_id, source) SELECT ?, id, 'manual' FROM users WHERE id = ?
             ON DUPLICATE KEY UPDATE source = 'manual'",
        )
        .bind(id)
        .bind(uid)
        .execute(&state.db)
        .await?;
    }
    sync_users(&state, input.user_ids.iter().copied().take(1000)).await?;
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

/// DELETE /api/admin/groups/{id}/members/{user_id}
pub async fn remove_member(State(state): State<AppState>, _admin: AdminUser, Path((id, user_id)): Path<(i64, i64)>) -> AppResult<Json<Value>> {
    sqlx::query("DELETE FROM group_members WHERE group_id = ? AND user_id = ?").bind(id).bind(user_id).execute(&state.db).await?;
    sync_user(&state, user_id).await?;
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInput {
    sso_claim: String,
}

/// PUT /api/admin/groups-settings
pub async fn settings(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: SettingsInput = parse(&body)?;
    let claim = trimmed(&input.sso_claim, 100, "Revendication")?;
    if !claim.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.:/".contains(&b)) {
        fail!(bad_request, "Nom de revendication invalide");
    }
    sqlx::query("INSERT INTO site_settings (name, value) VALUES ('groups', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
        .bind(json!({ "ssoClaim": claim }).to_string())
        .execute(&state.db)
        .await?;
    Ok(ok())
}

/// GET /api/admin/rooms : tous les canaux et équipes (privés compris), pour les lier à un groupe.
pub async fn all_rooms(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let rows: Vec<(i64, String, String, bool, Option<String>)> = sqlx::query_as(
        "SELECT r.id, r.name, r.type, r.is_team, t.name FROM rooms r LEFT JOIN rooms t ON t.id = r.team_id
         WHERE r.type <> 'dm' AND r.archived = FALSE ORDER BY r.is_team DESC, r.name",
    )
    .fetch_all(&state.db)
    .await?;
    let rooms: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, kind, team, team_name)| json!({ "id": id, "name": name, "type": kind, "isTeam": team, "teamName": team_name }))
        .collect();
    Ok(Json(json!({ "rooms": rooms })))
}
