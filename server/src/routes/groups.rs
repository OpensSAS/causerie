//! Équipes (administration) et synchronisation avec les groupes du SSO.
//!
//! Une équipe (table `user_groups`) réunit des personnes, ajoutées à la main ou d'après le SSO : à chaque
//! connexion SSO, les groupes du jeton (revendication « groups » par défaut) sont comparés au « nom SSO »
//! des équipes. Une équipe a des canaux (`group_rooms`) : ceux « rejoints d'office » reçoivent ses membres,
//! qui en sortent quand plus aucune de leurs équipes ne les y fait entrer ; les autres leur sont proposés.
//! Elle se mentionne par son identifiant (`handle`). Côté membres : voir `teams.rs`.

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
pub async fn sso_claim(state: &AppState) -> AppResult<String> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'groups'")
        .fetch_optional(&state.db)
        .await?;
    let v: Value = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Value::Null);
    Ok(v["ssoClaim"].as_str().filter(|c| !c.is_empty()).unwrap_or("groups").to_string())
}

/// Identifiant de mention tiré d'un nom : minuscules, sans accents, tirets à la place du reste.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        let plain = match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => "a",
            'ç' => "c",
            'é' | 'è' | 'ê' | 'ë' => "e",
            'î' | 'ï' | 'í' => "i",
            'ô' | 'ö' | 'ó' | 'õ' => "o",
            'ù' | 'û' | 'ü' | 'ú' => "u",
            'ÿ' => "y",
            'ñ' => "n",
            'œ' => "oe",
            'æ' => "ae",
            _ => "",
        };
        if !plain.is_empty() {
            out.push_str(plain);
        } else if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_matches(|c| c == '-' || c == '.' || c == '_').chars().take(28).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.len() < 2 { format!("equipe-{out}").trim_end_matches('-').to_string() } else { out }
}

/// L'identifiant est-il pris : mot réservé, autre équipe, ou identifiant d'un compte ?
async fn handle_taken(state: &AppState, handle: &str, except: i64) -> AppResult<bool> {
    if matches!(handle, "all" | "here" | "tous") {
        return Ok(true);
    }
    let team: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE handle = ? AND id <> ?")
        .bind(handle)
        .bind(except)
        .fetch_optional(&state.db)
        .await?;
    let user: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?").bind(handle).fetch_optional(&state.db).await?;
    Ok(team.is_some() || user.is_some())
}

/// Premier identifiant libre à partir du nom (« compta », puis « compta-2 »…).
async fn free_handle(state: &AppState, name: &str, except: i64) -> AppResult<String> {
    let base = slug(name);
    let mut handle = base.clone();
    let mut n = 1;
    while handle_taken(state, &handle, except).await? {
        n += 1;
        handle = format!("{base}-{n}");
    }
    Ok(handle)
}

/// Au démarrage : donne un identifiant aux équipes qui n'en ont pas (équipes d'avant la fusion).
pub async fn ensure_handles(state: &AppState) -> AppResult<()> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM user_groups WHERE handle IS NULL").fetch_all(&state.db).await?;
    for (id, name) in rows {
        let handle = free_handle(state, &name, id).await?;
        sqlx::query("UPDATE user_groups SET handle = ? WHERE id = ?").bind(handle).bind(id).execute(&state.db).await?;
    }
    Ok(())
}

/// Les équipes ont changé : les applications rechargent leur liste (mentions, annuaire).
async fn announce(state: &AppState) {
    state.hub.broadcast(&json!({ "type": "teams.changed" })).await;
}

/// Met à jour les canaux de tous les membres d'une équipe.
pub async fn sync_group(state: &AppState, group_id: i64) -> AppResult<()> {
    // Tous ceux que ce canal concerne : les membres de l'équipe, et ceux qu'une équipe a fait entrer quelque part.
    let mut ids: HashSet<i64> = group_member_ids(state, group_id).await?.into_iter().collect();
    let via: Vec<i64> = sqlx::query_scalar("SELECT DISTINCT user_id FROM room_members WHERE via_group").fetch_all(&state.db).await?;
    ids.extend(via);
    sync_users(state, ids).await
}

/// Met à jour les canaux d'un utilisateur d'après ses équipes.
pub async fn sync_user(state: &AppState, user_id: i64) -> AppResult<()> {
    let linked: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT gr.room_id FROM group_rooms gr JOIN group_members gm ON gm.group_id = gr.group_id
         JOIN users u ON u.id = gm.user_id
         WHERE gm.user_id = ? AND u.disabled = FALSE AND gr.auto_join",
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await?;
    let target: HashSet<i64> = linked.iter().copied().collect();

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
    // Entré par une équipe, mais plus aucune ne l'y fait entrer : retiré.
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

/// Groupes portés par un jeu de revendications. `path` : nom du champ (« groups ») ou chemin à points
/// (« realm_access.roles », pour les rôles de Keycloak). `None` : le champ n'y est pas.
pub fn claim_values(claims: &Value, path: &str) -> Option<Vec<String>> {
    let v = claims.get(path).or_else(|| path.split('.').try_fold(claims, |v, key| v.get(key)))?;
    match v {
        Value::Array(a) => Some(a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()),
        Value::String(s) => Some(s.split([',', ' ']).filter(|x| !x.is_empty()).map(str::to_string).collect()),
        _ => None,
    }
}

/// Un groupe du fournisseur correspond-il au « nom SSO » d'une équipe ? Sans tenir compte de la casse,
/// ni du chemin : Keycloak envoie « /salaries » ou « /societe/salaries » quand il transmet le chemin complet.
fn same_group(received: &str, sso_name: &str) -> bool {
    let (r, s) = (received.trim().trim_matches('/'), sso_name.trim().trim_matches('/'));
    r.eq_ignore_ascii_case(s) || r.rsplit('/').next().is_some_and(|last| last.eq_ignore_ascii_case(s))
}

/// Ce qu'une connexion SSO a donné : pour le journal du serveur et pour l'écran « Mon profil ».
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SsoReport {
    /// Champ attendu (réglage des équipes).
    pub claim: String,
    /// Le fournisseur a-t-il transmis ce champ ?
    pub found: bool,
    /// Où il a été lu : jeton d'identité, userinfo, jeton d'accès.
    pub source: String,
    /// Groupes reçus du fournisseur.
    pub received: Vec<String>,
    /// Équipes de Causerie retenues.
    pub teams: Vec<String>,
}

/// Connexion SSO : groupes transmis par le fournisseur → équipes de Causerie. `sources` : les jeux de
/// revendications reçus (jeton d'identité, userinfo, jeton d'accès), le premier qui porte le champ sert.
/// Si aucun ne le porte, rien ne change (un fournisseur mal réglé ne vide pas les équipes de tout le monde).
pub async fn sync_sso(state: &AppState, user_id: i64, who: &str, sources: &[(&str, &Value)]) -> AppResult<SsoReport> {
    let claim = sso_claim(state).await?;
    let mut report = SsoReport { claim: claim.clone(), ..Default::default() };
    let Some((source, names)) = sources.iter().find_map(|(label, claims)| claim_values(claims, &claim).map(|n| (*label, n))) else {
        for (label, claims) in sources {
            let keys: Vec<&str> = claims.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
            tracing::warn!("SSO : {who} : champ « {claim} » absent du {label}. Champs reçus : {}", keys.join(", "));
        }
        tracing::warn!("SSO : {who} : aucun groupe transmis par le fournisseur, équipes inchangées");
        return Ok(report);
    };
    report.found = true;
    report.source = source.to_string();
    report.received = names.clone();
    let mapped: Vec<(i64, String, String)> = sqlx::query_as("SELECT id, name, sso_name FROM user_groups WHERE sso_name IS NOT NULL")
        .fetch_all(&state.db)
        .await?;
    let kept: Vec<&(i64, String, String)> = mapped.iter().filter(|(_, _, sso)| names.iter().any(|n| same_group(n, sso))).collect();
    let wanted: HashSet<i64> = kept.iter().map(|(id, _, _)| *id).collect();
    report.teams = kept.iter().map(|(_, name, _)| name.clone()).collect();
    tracing::info!(
        "SSO : {who} : champ « {claim} » lu dans le {source} : [{}] ; équipes retenues : [{}] ; noms SSO attendus : [{}]",
        names.join(", "),
        report.teams.join(", "),
        mapped.iter().map(|(_, _, sso)| sso.as_str()).collect::<Vec<_>>().join(", "),
    );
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
    sync_user(state, user_id).await?;
    Ok(report)
}

/* ------------------------------ Administration ------------------------------ */

async fn group_json(state: &AppState, id: i64) -> AppResult<Value> {
    let (name, description, sso_name, handle): (String, String, Option<String>, Option<String>) =
        sqlx::query_as("SELECT name, description, sso_name, handle FROM user_groups WHERE id = ?")
            .bind(id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::not_found("Équipe introuvable"))?;
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), CAST(COALESCE(SUM(source = 'sso'), 0) AS SIGNED) FROM group_members WHERE group_id = ?",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let rooms: Vec<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT r.id, r.name, r.type, gr.auto_join FROM group_rooms gr JOIN rooms r ON r.id = gr.room_id WHERE gr.group_id = ? ORDER BY r.name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    Ok(json!({
        "id": id, "name": name, "handle": handle, "description": description, "ssoName": sso_name,
        "memberCount": counts.0, "ssoMemberCount": counts.1,
        "rooms": rooms.into_iter()
            .map(|(id, name, kind, auto)| json!({ "id": id, "name": name, "type": kind, "autoJoin": auto }))
            .collect::<Vec<_>>(),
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
    /// Identifiant de mention (@compta).
    handle: Option<String>,
    /// Chaîne vide : pas de lien avec le SSO.
    sso_name: Option<String>,
    /// Canaux de l'équipe ; `auto_join` : ses membres y entrent d'office.
    rooms: Option<Vec<RoomLink>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomLink {
    id: i64,
    #[serde(default = "yes")]
    auto_join: bool,
}

fn yes() -> bool {
    true
}

async fn apply(state: &AppState, id: i64, input: &GroupInput) -> AppResult<()> {
    if let Some(name) = &input.name {
        let name = trimmed(name, 60, "Nom")?;
        if name.is_empty() {
            fail!(bad_request, "Nom de l'équipe manquant");
        }
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE name = ? AND id <> ?")
            .bind(&name)
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
        if taken.is_some() {
            fail!(conflict, "Une équipe porte déjà ce nom");
        }
        sqlx::query("UPDATE user_groups SET name = ? WHERE id = ?").bind(name).bind(id).execute(&state.db).await?;
    }
    if let Some(handle) = &input.handle {
        let handle = trimmed(handle, 32, "Identifiant")?.trim_start_matches('@').to_lowercase();
        let valid = handle.len() >= 2
            && handle.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
            && handle.as_bytes()[0].is_ascii_alphanumeric();
        if !valid {
            fail!(bad_request, "Identifiant invalide : 2 à 32 caractères, lettres sans accent, chiffres, . _ -");
        }
        if handle_taken(state, &handle, id).await? {
            fail!(conflict, "Cet identifiant est déjà pris (par une équipe, un compte ou un mot réservé)");
        }
        sqlx::query("UPDATE user_groups SET handle = ? WHERE id = ?").bind(handle).bind(id).execute(&state.db).await?;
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
                fail!(conflict, "Une autre équipe est déjà liée à ce groupe SSO");
            }
        }
        let old: Option<String> = sqlx::query_scalar("SELECT sso_name FROM user_groups WHERE id = ?").bind(id).fetch_one(&state.db).await?;
        sqlx::query("UPDATE user_groups SET sso_name = ? WHERE id = ?").bind(&sso).bind(id).execute(&state.db).await?;
        // Lien SSO changé : les membres venus du SSO seront recalculés à leur prochaine connexion.
        if old != sso {
            sqlx::query("DELETE FROM group_members WHERE group_id = ? AND source = 'sso'").bind(id).execute(&state.db).await?;
        }
    }
    if let Some(rooms) = &input.rooms {
        if rooms.len() > 200 {
            fail!(bad_request, "200 canaux au plus");
        }
        let mut tx = state.db.begin().await?;
        sqlx::query("DELETE FROM group_rooms WHERE group_id = ?").bind(id).execute(&mut *tx).await?;
        for link in rooms {
            sqlx::query(
                "INSERT IGNORE INTO group_rooms (group_id, room_id, auto_join)
                 SELECT ?, id, ? FROM rooms WHERE id = ? AND type <> 'dm' AND parent_id IS NULL",
            )
            .bind(id)
            .bind(link.auto_join)
            .bind(link.id)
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
        fail!(bad_request, "Nom de l'équipe manquant");
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE name = ?").bind(&name).fetch_optional(&state.db).await?;
    if exists.is_some() {
        fail!(conflict, "Une équipe porte déjà ce nom");
    }
    let handle = free_handle(&state, &name, 0).await?;
    let id = sqlx::query("INSERT INTO user_groups (name, handle, created_at) VALUES (?, ?, ?)")
        .bind(&name)
        .bind(handle)
        .bind(now_ms())
        .execute(&state.db)
        .await?
        .last_insert_id() as i64;
    if let Err(e) = apply(&state, id, &input).await {
        sqlx::query("DELETE FROM user_groups WHERE id = ?").bind(id).execute(&state.db).await?;
        return Err(e);
    }
    sync_group(&state, id).await?;
    announce(&state).await;
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

/// PATCH /api/admin/groups/{id}
pub async fn update(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: GroupInput = parse(&body)?;
    let before = group_member_ids(&state, id).await?;
    group_json(&state, id).await?;
    apply(&state, id, &input).await?;
    sync_users(&state, before).await?;
    sync_group(&state, id).await?;
    announce(&state).await;
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

/// DELETE /api/admin/groups/{id} : les membres quittent les canaux que seul ce groupe leur ouvrait.
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let members = group_member_ids(&state, id).await?;
    sqlx::query("DELETE FROM user_groups WHERE id = ?").bind(id).execute(&state.db).await?;
    sync_users(&state, members).await?;
    announce(&state).await;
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
    announce(&state).await;
    Ok(Json(json!({ "group": group_json(&state, id).await? })))
}

/// DELETE /api/admin/groups/{id}/members/{user_id}
pub async fn remove_member(State(state): State<AppState>, _admin: AdminUser, Path((id, user_id)): Path<(i64, i64)>) -> AppResult<Json<Value>> {
    sqlx::query("DELETE FROM group_members WHERE group_id = ? AND user_id = ?").bind(id).bind(user_id).execute(&state.db).await?;
    sync_user(&state, user_id).await?;
    announce(&state).await;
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

/// GET /api/admin/rooms : tous les canaux (privés compris), pour les donner à une équipe.
pub async fn all_rooms(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT id, name, type FROM rooms WHERE type <> 'dm' AND parent_id IS NULL AND archived = FALSE ORDER BY name",
    )
    .fetch_all(&state.db)
    .await?;
    let rooms: Vec<Value> = rows.into_iter().map(|(id, name, kind)| json!({ "id": id, "name": name, "type": kind })).collect();
    Ok(Json(json!({ "rooms": rooms })))
}
