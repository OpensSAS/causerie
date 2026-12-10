//! Rétention des messages : les messages (et leurs fichiers) plus anciens qu'une durée donnée
//! sont supprimés automatiquement, une fois par heure.
//!
//! Règle générale (réglages d'administration) et durée propre à un salon (`rooms.retention_days` :
//! NULL suit la règle générale, 0 garde tout, N supprime après N jours même si la règle générale
//! est désactivée). Les messages épinglés peuvent être gardés.

use axum::{body::Bytes, extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use super::parse;
use crate::{
    auth::AdminUser,
    error::AppResult,
    fail,
    state::{now_ms, AppState},
};

const DAY_MS: i64 = 86_400_000;

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_days")]
    days: i64,
    /// Durée propre aux messages directs (None : la même que les canaux).
    #[serde(default)]
    dm_days: Option<i64>,
    #[serde(default = "yes")]
    keep_pinned: bool,
    /// Ne supprimer que les fichiers joints (le texte reste).
    #[serde(default)]
    files_only: bool,
}

fn default_days() -> i64 {
    365
}
fn yes() -> bool {
    true
}

fn to_json(s: &Settings) -> Value {
    json!({ "enabled": s.enabled, "days": s.days, "dmDays": s.dm_days, "keepPinned": s.keep_pinned, "filesOnly": s.files_only })
}

async fn load(state: &AppState) -> AppResult<Settings> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'retention'").fetch_optional(&state.db).await?;
    Ok(raw
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or(Settings { enabled: false, days: 365, dm_days: None, keep_pinned: true, files_only: false }))
}

/// GET /api/admin/retention : réglages et salons qui ont leur propre durée.
pub async fn get_settings(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let s = load(&state).await?;
    let rooms: Vec<(i64, Option<String>, Option<String>, i32)> = sqlx::query_as(
        "SELECT id, name, title, retention_days FROM rooms WHERE retention_days IS NOT NULL ORDER BY COALESCE(title, name)",
    )
    .fetch_all(&state.db)
    .await?;
    let rooms: Vec<Value> = rooms
        .into_iter()
        .map(|(id, name, title, days)| json!({ "id": id, "name": title.or(name), "days": days }))
        .collect();
    Ok(Json(json!({ "settings": to_json(&s), "rooms": rooms })))
}

/// PUT /api/admin/retention
pub async fn save_settings(State(state): State<AppState>, admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let s: Settings = parse(&body)?;
    if !(1..=36_500).contains(&s.days) || s.dm_days.is_some_and(|d| !(1..=36_500).contains(&d)) {
        fail!(bad_request, "Durée invalide (1 jour à 100 ans)");
    }
    sqlx::query("INSERT INTO site_settings (name, value) VALUES ('retention', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
        .bind(to_json(&s).to_string())
        .execute(&state.db)
        .await?;
    get_settings(State(state), admin).await
}

/// POST /api/admin/retention/run : purge immédiate (sinon, toutes les heures).
pub async fn run_now(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let (messages, files) = purge(&state).await?;
    Ok(Json(json!({ "messages": messages, "files": files })))
}

/// Durée de conservation (jours) des salons concernés par la purge.
async fn room_limits(state: &AppState, s: &Settings) -> AppResult<Vec<(i64, i64)>> {
    let rows: Vec<(i64, String, Option<i32>)> = sqlx::query_as("SELECT id, type, retention_days FROM rooms").fetch_all(&state.db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, kind, own)| match own {
            Some(0) => None,
            Some(d) => Some((id, d as i64)),
            None if s.enabled => Some((id, if kind == "dm" { s.dm_days.unwrap_or(s.days) } else { s.days })),
            None => None,
        })
        .collect())
}

/// Supprime ce qui a dépassé sa durée de conservation. Renvoie (messages, fichiers) supprimés.
pub async fn purge(state: &AppState) -> AppResult<(u64, u64)> {
    let s = load(state).await?;
    let now = now_ms();
    let (mut messages, mut files) = (0u64, 0u64);
    for (room_id, days) in room_limits(state, &s).await? {
        let cutoff = now - days * DAY_MS;
        let pinned = if s.keep_pinned { "AND m.pinned_at IS NULL" } else { "" };
        // Fichiers des messages concernés.
        let stored: Vec<(i64, String)> = sqlx::query_as(&format!(
            "SELECT a.id, a.stored_name FROM attachments a JOIN messages m ON m.id = a.message_id
             WHERE m.room_id = ? AND m.created_at < ? {pinned}"
        ))
        .bind(room_id)
        .bind(cutoff)
        .fetch_all(&state.db)
        .await?;
        if !stored.is_empty() {
            for (id, _) in &stored {
                sqlx::query("DELETE FROM attachments WHERE id = ?").bind(id).execute(&state.db).await?;
            }
            files += stored.len() as u64;
            super::files::remove_stored_files(state, stored.into_iter().map(|(_, n)| n).collect()).await;
        }
        if s.files_only {
            continue;
        }
        // Réponses d'abord, puis les messages sans réponse restante (un fil récent garde son début).
        let replies = sqlx::query(&format!("DELETE FROM messages m WHERE m.room_id = ? AND m.parent_id IS NOT NULL AND m.created_at < ? {pinned}"))
            .bind(room_id)
            .bind(cutoff)
            .execute(&state.db)
            .await?
            .rows_affected();
        let roots = sqlx::query(&format!(
            "DELETE m FROM messages m LEFT JOIN messages r ON r.parent_id = m.id
             WHERE m.room_id = ? AND m.parent_id IS NULL AND m.created_at < ? AND r.id IS NULL {pinned}"
        ))
        .bind(room_id)
        .bind(cutoff)
        .execute(&state.db)
        .await?
        .rows_affected();
        messages += replies + roots;
    }
    if messages + files > 0 {
        super::audit::log(state, 0, "retention.purge", "", json!({ "messages": messages, "files": files })).await;
        tracing::info!("rétention : {messages} message(s) et {files} fichier(s) supprimés");
    }
    Ok((messages, files))
}
