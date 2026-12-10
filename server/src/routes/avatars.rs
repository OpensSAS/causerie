//! Photos de profil.
//!
//! L'interface réduit l'image (256 px) avant l'envoi. Le serveur n'accepte que de petites
//! images PNG, JPEG, WebP ou GIF, reconnues à leur contenu et non à leur nom.
//! Le nom de fichier est aléatoire et change à chaque envoi : l'image peut donc être servie
//! sans session (les balises <img> des applications n'en envoient pas) et mise en cache longtemps.

use std::path::PathBuf;

use axum::{
    extract::{Multipart, Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rand::RngCore;
use serde_json::{json, Value};

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    fail,
    model::get_user,
    state::AppState,
};

const MAX_AVATAR_BYTES: usize = 1024 * 1024;

fn avatar_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("avatars")
}

/// Type d'image d'après les premiers octets.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn valid_name(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn remove_file(state: &AppState, name: Option<String>) {
    if let Some(name) = name.filter(|n| valid_name(n)) {
        let _ = tokio::fs::remove_file(avatar_dir(state).join(name)).await;
    }
}

async fn updated(state: &AppState, user_id: i64) -> AppResult<Json<Value>> {
    let u = get_user(state, user_id).await?.ok_or_else(|| AppError::not_found("Utilisateur introuvable"))?;
    let me = crate::model::public_user(state, &u).await;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": me })).await;
    Ok(Json(json!({ "user": me })))
}

/// POST /api/me/avatar (multipart, champ « avatar »)
pub async fn upload(State(state): State<AppState>, user: AuthUser, mut multipart: Multipart) -> AppResult<Json<Value>> {
    let mut data: Option<Vec<u8>> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))?
    {
        if field.name() != Some("avatar") {
            continue;
        }
        let mut buf = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))? {
            if buf.len() + chunk.len() > MAX_AVATAR_BYTES {
                fail!(payload_too_large, "Image trop lourde (1 Mo au plus)");
            }
            buf.extend_from_slice(&chunk);
        }
        data = Some(buf);
        break;
    }
    let Some(data) = data else { fail!(bad_request, "Aucune image reçue") };
    if image_type(&data).is_none() {
        fail!(bad_request, "Format d'image non pris en charge (PNG, JPEG, WebP ou GIF)");
    }

    let mut raw = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut raw);
    let name = hex::encode(raw);
    let dir = avatar_dir(&state);
    tokio::fs::create_dir_all(&dir).await?;
    tokio::fs::write(dir.join(&name), &data).await?;

    let old: Option<String> = sqlx::query_scalar("SELECT avatar FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    sqlx::query("UPDATE users SET avatar = ? WHERE id = ?").bind(&name).bind(user.id).execute(&state.db).await?;
    remove_file(&state, old).await;
    updated(&state, user.id).await
}

/// DELETE /api/me/avatar
pub async fn remove(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let old: Option<String> = sqlx::query_scalar("SELECT avatar FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    sqlx::query("UPDATE users SET avatar = NULL WHERE id = ?").bind(user.id).execute(&state.db).await?;
    remove_file(&state, old).await;
    updated(&state, user.id).await
}

/// GET /api/avatars/{name} : sans session.
pub async fn get(State(state): State<AppState>, Path(name): Path<String>) -> AppResult<Response> {
    if !valid_name(&name) {
        fail!(not_found, "Image introuvable");
    }
    let data = tokio::fs::read(avatar_dir(&state).join(&name))
        .await
        .map_err(|_| AppError::not_found("Image introuvable"))?;
    let Some(mime) = image_type(&data) else { fail!(not_found, "Image introuvable") };
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "sandbox"),
        ],
        data,
    )
        .into_response())
}
