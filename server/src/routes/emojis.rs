//! Emoji personnalisés : images envoyées par un administrateur, utilisées dans les messages et
//! les réactions sous la forme `:nom:`.

use axum::{
    extract::{Multipart, Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rand::RngCore;
use serde_json::{json, Value};

use super::branding::{sniff, valid_file};
use crate::{
    auth::{AdminUser, AuthUser},
    error::{AppError, AppResult},
    fail,
    state::{now_ms, AppState},
};

const MAX_BYTES: usize = 512 * 1024;

fn dir(state: &AppState) -> std::path::PathBuf {
    state.config.data_dir.join("emojis")
}

/// Nom utilisable : lettres minuscules, chiffres, « _ » et « - », 2 à 40 caractères.
fn valid_name(name: &str) -> bool {
    (2..=40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

async fn all(state: &AppState) -> AppResult<Vec<Value>> {
    let rows: Vec<(i64, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT e.id, e.name, e.file, u.display_name, e.created_at FROM custom_emojis e
         LEFT JOIN users u ON u.id = e.created_by ORDER BY e.name",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, file, by, at)| json!({ "id": id, "name": name, "url": format!("/api/emojis/files/{file}"), "createdBy": by, "createdAt": at }))
        .collect())
}

async fn announce(state: &AppState) {
    if let Ok(list) = all(state).await {
        state.hub.broadcast(&json!({ "type": "emojis.updated", "emojis": list })).await;
    }
}

/// GET /api/emojis
pub async fn list(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "emojis": all(&state).await? })))
}

/// POST /api/admin/emojis (multipart : name, file)
pub async fn create(State(state): State<AppState>, admin: AdminUser, mut multipart: Multipart) -> AppResult<Json<Value>> {
    let mut name = String::new();
    let mut data = Vec::new();
    while let Some(mut field) = multipart.next_field().await.map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))? {
        match field.name() {
            Some("name") => {
                name = field.text().await.map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))?;
            }
            Some("file") => {
                while let Some(chunk) = field.chunk().await.map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))? {
                    if data.len() + chunk.len() > MAX_BYTES {
                        fail!(payload_too_large, "Image trop lourde (512 Ko au plus)");
                    }
                    data.extend_from_slice(&chunk);
                }
            }
            _ => {}
        }
    }
    let name = name.trim().trim_matches(':').to_lowercase();
    if !valid_name(&name) {
        fail!(bad_request, "Nom invalide : 2 à 40 caractères, lettres minuscules, chiffres, _ ou -");
    }
    let Some((mime, ext)) = sniff(&data) else { fail!(bad_request, "Image attendue (PNG, JPEG, GIF ou WebP)") };
    if !matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp") {
        fail!(bad_request, "Image attendue (PNG, JPEG, GIF ou WebP)");
    }
    let taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM custom_emojis WHERE name = ?)").bind(&name).fetch_one(&state.db).await?;
    if taken {
        fail!(conflict, "Un emoji porte déjà ce nom");
    }
    let mut raw = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut raw);
    let file = format!("{}.{ext}", hex::encode(raw));
    tokio::fs::create_dir_all(dir(&state)).await?;
    tokio::fs::write(dir(&state).join(&file), &data).await?;
    sqlx::query("INSERT INTO custom_emojis (name, file, created_by, created_at) VALUES (?, ?, ?, ?)")
        .bind(&name)
        .bind(&file)
        .bind(admin.0.id)
        .bind(now_ms())
        .execute(&state.db)
        .await?;
    announce(&state).await;
    Ok(Json(json!({ "emojis": all(&state).await? })))
}

/// DELETE /api/admin/emojis/{id}
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    let row: Option<(String, String)> = sqlx::query_as("SELECT name, file FROM custom_emojis WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
    let Some((_name, file)) = row else { fail!(not_found, "Emoji introuvable") };
    sqlx::query("DELETE FROM custom_emojis WHERE id = ?").bind(id).execute(&state.db).await?;
    if valid_file(&file) {
        let _ = tokio::fs::remove_file(dir(&state).join(&file)).await;
    }
    announce(&state).await;
    Ok(Json(json!({ "emojis": all(&state).await? })))
}

/// GET /api/emojis/files/{file} (sans session, comme les avatars)
pub async fn file(State(state): State<AppState>, Path(file): Path<String>) -> AppResult<Response> {
    if !valid_file(&file) {
        fail!(not_found, "Fichier introuvable");
    }
    let data = tokio::fs::read(dir(&state).join(&file)).await.map_err(|_| AppError::not_found("Fichier introuvable"))?;
    let Some((mime, _)) = sniff(&data) else { fail!(not_found, "Fichier introuvable") };
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
        data,
    )
        .into_response())
}
