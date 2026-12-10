//! Journal d'audit : qui a fait quoi en administration et sur la sécurité des comptes.

use axum::{
    extract::{Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::AdminUser,
    error::AppResult,
    state::{now_ms, AppState},
};

/// Ajoute une ligne au journal. Une erreur d'écriture est consignée, jamais remontée :
/// l'action elle-même a déjà eu lieu.
pub async fn log(state: &AppState, user_id: i64, action: &str, target: &str, details: Value) {
    let details = if details.as_object().is_some_and(|o| o.is_empty()) { None } else { Some(details.to_string()) };
    let r = sqlx::query("INSERT INTO audit_log (at, user_id, action, target, details) VALUES (?, ?, ?, ?, ?)")
        .bind(now_ms())
        .bind(if user_id > 0 { Some(user_id) } else { None })
        .bind(action)
        .bind(target.chars().take(200).collect::<String>())
        .bind(details)
        .execute(&state.db)
        .await;
    if let Err(e) = r {
        tracing::warn!("journal d'audit : {e}");
    }
}

#[derive(Deserialize)]
pub struct AuditQuery {
    /// Avant cet identifiant (pagination).
    before: Option<i64>,
    /// Préfixe d'action (ex. « user. »).
    action: Option<String>,
    /// Texte cherché dans la cible ou l'auteur.
    q: Option<String>,
}

/// GET /api/admin/audit
pub async fn list(State(state): State<AppState>, _admin: AdminUser, Query(q): Query<AuditQuery>) -> AppResult<Json<Value>> {
    let action = q.action.unwrap_or_default();
    let text = q.q.unwrap_or_default();
    let rows: Vec<(i64, i64, Option<i64>, Option<String>, Option<String>, String, String, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.at, a.user_id, u.username, u.display_name, a.action, a.target, a.details
         FROM audit_log a LEFT JOIN users u ON u.id = a.user_id
         WHERE a.id < ? AND a.action LIKE CONCAT(?, '%')
           AND (? = '' OR a.target LIKE CONCAT('%', ?, '%') OR u.username LIKE CONCAT('%', ?, '%') OR u.display_name LIKE CONCAT('%', ?, '%'))
         ORDER BY a.id DESC LIMIT 100",
    )
    .bind(q.before.unwrap_or(i64::MAX))
    .bind(&action)
    .bind(&text)
    .bind(&text)
    .bind(&text)
    .bind(&text)
    .fetch_all(&state.db)
    .await?;
    let has_more = rows.len() == 100;
    let entries: Vec<Value> = rows
        .into_iter()
        .map(|(id, at, uid, username, name, action, target, details)| {
            json!({
                "id": id, "at": at, "action": action, "target": target,
                "user": uid.map(|id| json!({ "id": id, "username": username, "displayName": name })),
                "details": details.and_then(|d| serde_json::from_str::<Value>(&d).ok()),
            })
        })
        .collect();
    Ok(Json(json!({ "entries": entries, "hasMore": has_more })))
}
