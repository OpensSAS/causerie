//! Rôles et permissions. Un compte a un rôle global : « admin » (tous les droits, non modifiable),
//! « user » (par défaut), « guest » (invité) ou un rôle personnalisé. Chaque rôle sauf « admin »
//! a une liste de permissions, modifiable dans les réglages.
//!
//! Les limites propres aux invités (voir seulement leurs canaux, pas d'annuaire, pas de création
//! de canal) restent imposées quelles que soient les cases cochées pour le rôle « guest ».

use std::collections::{HashMap, HashSet};
use std::sync::{OnceLock, RwLock};

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{parse, trimmed};
use crate::{
    auth::{AdminUser, AuthUser},
    error::{AppError, AppResult},
    fail,
    state::{now_ms, AppState},
};

/// Permissions connues : (clé, libellé, groupe, applicable aux invités).
pub const PERMISSIONS: &[(&str, &str, &str, bool)] = &[
    ("create-channel", "Créer des canaux publics", "Canaux", false),
    ("create-private", "Créer des canaux privés", "Canaux", false),
    ("create-team", "Créer des équipes", "Canaux", false),
    ("create-discussion", "Lancer des discussions", "Canaux", false),
    ("browse-directory", "Parcourir l'annuaire des canaux", "Canaux", false),
    ("start-dm", "Écrire en message direct", "Messages", true),
    ("upload-files", "Envoyer des fichiers", "Messages", true),
    ("edit-own-messages", "Modifier ses messages", "Messages", true),
    ("delete-own-messages", "Supprimer ses messages", "Messages", true),
    ("mention-all", "Mentionner tout le canal (@all, @here)", "Messages", true),
    ("create-polls", "Créer des sondages", "Messages", true),
    ("react", "Réagir aux messages", "Messages", true),
];

fn cache() -> &'static RwLock<HashMap<String, HashSet<String>>> {
    static C: OnceLock<RwLock<HashMap<String, HashSet<String>>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Recharge les permissions depuis la base (au démarrage et après chaque modification).
pub async fn load(state: &AppState) -> AppResult<()> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT name, permissions FROM roles").fetch_all(&state.db).await?;
    let map = rows
        .into_iter()
        .map(|(name, perms)| (name, serde_json::from_str::<Vec<String>>(&perms).unwrap_or_default().into_iter().collect()))
        .collect();
    *cache().write().expect("verrou") = map;
    Ok(())
}

/// Le compte a-t-il cette permission ? Un rôle inconnu se comporte comme « user ».
pub fn has(user: &AuthUser, perm: &str) -> bool {
    role_has(&user.role, perm)
}

pub fn role_has(role: &str, perm: &str) -> bool {
    if role == "admin" {
        return true;
    }
    let map = cache().read().expect("verrou");
    let set = map.get(role).or_else(|| map.get("user"));
    set.is_some_and(|s| s.contains(perm))
}

/// Refuse l'action sans la permission.
pub fn require(user: &AuthUser, perm: &str) -> AppResult<()> {
    if has(user, perm) {
        return Ok(());
    }
    let label = PERMISSIONS.iter().find(|p| p.0 == perm).map(|p| p.1).unwrap_or(perm);
    Err(AppError::forbidden(format!("Votre rôle ne permet pas de faire cela ({})", label.to_lowercase())))
}

/// Le rôle existe (pour l'attribuer à un compte).
pub fn exists(name: &str) -> bool {
    name == "admin" || cache().read().expect("verrou").contains_key(name)
}

/// Permissions du compte connecté (pour masquer les boutons inutiles).
pub fn of_role(role: &str) -> Vec<&'static str> {
    PERMISSIONS.iter().map(|p| p.0).filter(|p| role_has(role, p)).collect()
}

async fn all(state: &AppState) -> AppResult<Vec<Value>> {
    let rows: Vec<(String, String, String, String, bool, i64)> = sqlx::query_as(
        "SELECT r.name, r.label, r.description, r.permissions, r.builtin,
                (SELECT COUNT(*) FROM users u WHERE u.role = r.name AND u.disabled = FALSE)
         FROM roles r ORDER BY r.builtin DESC, r.label",
    )
    .fetch_all(&state.db)
    .await?;
    let admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = FALSE").fetch_one(&state.db).await?;
    let mut out = vec![json!({ "name": "admin", "label": "Administrateur", "description": "Tous les droits, y compris les réglages",
        "permissions": PERMISSIONS.iter().map(|p| p.0).collect::<Vec<_>>(), "builtin": true, "locked": true, "userCount": admins })];
    for (name, label, description, perms, builtin, count) in rows {
        let perms: Vec<String> = serde_json::from_str(&perms).unwrap_or_default();
        out.push(json!({ "name": name, "label": label, "description": description, "permissions": perms, "builtin": builtin, "userCount": count }));
    }
    Ok(out)
}

/// GET /api/roles : noms des rôles, pour l'affichage (badges, fiches profil).
pub async fn public_list(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Value>> {
    let roles: Vec<Value> = all(&state).await?.into_iter().map(|r| json!({ "name": r["name"], "label": r["label"] })).collect();
    Ok(Json(json!({ "roles": roles })))
}

/// GET /api/admin/roles : rôles et grille des permissions.
pub async fn admin_list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let perms: Vec<Value> = PERMISSIONS
        .iter()
        .map(|(key, label, group, guest)| json!({ "key": key, "label": label, "group": group, "guestAllowed": guest }))
        .collect();
    Ok(Json(json!({ "roles": all(&state).await?, "permissions": perms })))
}

#[derive(Deserialize)]
pub struct RoleInput {
    label: Option<String>,
    description: Option<String>,
    permissions: Option<Vec<String>>,
}

fn clean_perms(list: &[String]) -> String {
    let keep: Vec<&str> = PERMISSIONS.iter().map(|p| p.0).filter(|k| list.iter().any(|x| x == k)).collect();
    serde_json::to_string(&keep).expect("json")
}

/// Identifiant technique dérivé du nom : « Chef de projet » → « chef-de-projet ».
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        let c = match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(40).collect()
}

/// POST /api/admin/roles { label, description?, permissions? }
pub async fn create(State(state): State<AppState>, admin: AdminUser, body: Bytes) -> AppResult<Response> {
    let input: RoleInput = parse(&body)?;
    let label = trimmed(input.label.as_deref().unwrap_or(""), 60, "Nom")?;
    if label.is_empty() {
        fail!(bad_request, "Donnez un nom au rôle");
    }
    let name = slug(&label);
    if name.len() < 2 || matches!(name.as_str(), "admin" | "user" | "guest" | "bot") {
        fail!(bad_request, "Nom de rôle indisponible");
    }
    let taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM roles WHERE name = ?)").bind(&name).fetch_one(&state.db).await?;
    if taken {
        fail!(conflict, "Ce rôle existe déjà");
    }
    // Par défaut, les droits du rôle « user ».
    let perms: String = match &input.permissions {
        Some(p) => clean_perms(p),
        None => sqlx::query_scalar("SELECT permissions FROM roles WHERE name = 'user'").fetch_one(&state.db).await?,
    };
    sqlx::query("INSERT INTO roles (name, label, description, permissions, builtin, created_at) VALUES (?, ?, ?, ?, FALSE, ?)")
        .bind(&name)
        .bind(&label)
        .bind(trimmed(input.description.as_deref().unwrap_or(""), 200, "Description")?)
        .bind(perms)
        .bind(now_ms())
        .execute(&state.db)
        .await?;
    load(&state).await?;
    Ok((StatusCode::CREATED, admin_list(State(state), admin).await?).into_response())
}

/// PATCH /api/admin/roles/{name}
pub async fn update(State(state): State<AppState>, admin: AdminUser, Path(name): Path<String>, body: Bytes) -> AppResult<Json<Value>> {
    let input: RoleInput = parse(&body)?;
    if name == "admin" {
        fail!(bad_request, "Le rôle administrateur a toujours tous les droits");
    }
    let found: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM roles WHERE name = ?)").bind(&name).fetch_one(&state.db).await?;
    if !found {
        fail!(not_found, "Rôle introuvable");
    }
    if let Some(label) = &input.label {
        let label = trimmed(label, 60, "Nom")?;
        if label.is_empty() {
            fail!(bad_request, "Donnez un nom au rôle");
        }
        sqlx::query("UPDATE roles SET label = ? WHERE name = ?").bind(label).bind(&name).execute(&state.db).await?;
    }
    if let Some(d) = &input.description {
        sqlx::query("UPDATE roles SET description = ? WHERE name = ?").bind(trimmed(d, 200, "Description")?).bind(&name).execute(&state.db).await?;
    }
    if let Some(p) = &input.permissions {
        sqlx::query("UPDATE roles SET permissions = ? WHERE name = ?").bind(clean_perms(p)).bind(&name).execute(&state.db).await?;
    }
    load(&state).await?;
    announce(&state).await;
    admin_list(State(state), admin).await
}

/// DELETE /api/admin/roles/{name} : les comptes de ce rôle repassent « user ».
pub async fn remove(State(state): State<AppState>, admin: AdminUser, Path(name): Path<String>) -> AppResult<Json<Value>> {
    let builtin: Option<bool> = sqlx::query_scalar("SELECT builtin FROM roles WHERE name = ?").bind(&name).fetch_optional(&state.db).await?;
    match builtin {
        None => fail!(not_found, "Rôle introuvable"),
        Some(true) => fail!(bad_request, "Ce rôle fait partie de Causerie : il ne peut pas être supprimé"),
        Some(false) => {}
    }
    sqlx::query("UPDATE users SET role = 'user' WHERE role = ?").bind(&name).execute(&state.db).await?;
    sqlx::query("DELETE FROM roles WHERE name = ?").bind(&name).execute(&state.db).await?;
    load(&state).await?;
    announce(&state).await;
    admin_list(State(state), admin).await
}

/// Les fenêtres ouvertes rechargent leurs droits (boutons affichés ou non).
async fn announce(state: &AppState) {
    state.hub.broadcast(&json!({ "type": "roles.updated" })).await;
}
