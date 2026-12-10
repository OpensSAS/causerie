//! Fichiers joints : envoi, téléchargement, nettoyage.

use std::path::PathBuf;

use axum::{
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    fail,
    model::{attachment_json, get_member, sign_file, AttachmentRow},
    state::{now_ms, AppState},
};

pub fn upload_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("uploads")
}

pub async fn remove_stored_files(state: &AppState, names: Vec<String>) {
    let dir = upload_dir(state);
    for name in names {
        let _ = tokio::fs::remove_file(dir.join(name)).await;
    }
}

fn clean_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | '\r' | '\n' | '\0') { '_' } else { c })
        .take(200)
        .collect();
    if cleaned.trim().is_empty() { "fichier".into() } else { cleaned }
}

pub async fn upload(State(state): State<AppState>, user: AuthUser, mut multipart: Multipart) -> AppResult<Response> {
    super::roles::require(&user, "upload-files")?;
    // Freins : 120 envois par heure, et pas plus de 20 fichiers « maximum » en attente d'être postés.
    state.limits.take(&format!("upload:user:{}", user.id), 120, crate::limits::HOUR)?;
    let pending: i64 = sqlx::query_scalar("SELECT CAST(COALESCE(SUM(size), 0) AS SIGNED) FROM attachments WHERE uploader_id = ? AND message_id IS NULL")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    if pending as u64 > state.config.max_upload_bytes.saturating_mul(20) {
        fail!(too_many_requests, "Trop de fichiers envoyés sans être postés : réessayez plus tard");
    }
    let dir = upload_dir(&state);
    let max = state.config.max_upload_bytes;
    let mut out: Vec<Value> = Vec::new();

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))?
    {
        if field.name() != Some("files") || out.len() >= 10 {
            continue;
        }
        let filename = clean_filename(field.file_name().unwrap_or("fichier"));
        let mime = field
            .content_type()
            .filter(|m| m.len() <= 100 && m.contains('/'))
            .unwrap_or("application/octet-stream")
            .to_string();

        let mut raw = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut raw);
        let stored = hex::encode(raw);
        let path = dir.join(&stored);
        let mut file = tokio::fs::File::create(&path).await?;
        let mut size: u64 = 0;
        loop {
            let chunk = match field.chunk().await {
                Ok(Some(c)) => c,
                Ok(None) => break,
                Err(e) => {
                    drop(file);
                    let _ = tokio::fs::remove_file(&path).await;
                    fail!(bad_request, "Envoi interrompu : {e}");
                }
            };
            size += chunk.len() as u64;
            if size > max {
                drop(file);
                let _ = tokio::fs::remove_file(&path).await;
                return Err(AppError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    format!("Fichier trop volumineux (max {} Mo)", max / 1024 / 1024),
                ));
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;

        let id = sqlx::query(
            "INSERT INTO attachments (uploader_id, filename, mime, size, stored_name, created_at) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(user.id)
        .bind(&filename)
        .bind(&mime)
        .bind(size as i64)
        .bind(&stored)
        .bind(now_ms())
        .execute(&state.db)
        .await?
        .last_insert_id() as i64;
        out.push(attachment_json(
            &state,
            &AttachmentRow { id, message_id: None, filename, mime, size: size as i64 },
        ));
    }
    Ok((StatusCode::CREATED, Json(json!({ "attachments": out }))).into_response())
}

#[derive(Deserialize)]
pub struct SignedQuery {
    exp: Option<i64>,
    sig: Option<String>,
}

/// Types affichés directement dans le navigateur ; tout le reste est téléchargé.
const INLINE_TYPES: &[&str] = &[
    "image/png", "image/jpeg", "image/gif", "image/webp", "application/pdf",
    "video/mp4", "video/webm", "audio/mpeg", "audio/ogg", "audio/webm", "audio/mp4",
];

/// Accès par lien signé (balises <img>, applications) ou par session + appartenance au salon.
pub async fn download(
    State(state): State<AppState>,
    user: Result<AuthUser, AppError>,
    Path((id, _name)): Path<(i64, String)>,
    Query(q): Query<SignedQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    #[derive(sqlx::FromRow)]
    struct Row {
        uploader_id: i64,
        filename: String,
        mime: String,
        stored_name: String,
        room_id: Option<i64>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT a.uploader_id, a.filename, a.mime, a.stored_name, m.room_id
         FROM attachments a LEFT JOIN messages m ON m.id = a.message_id WHERE a.id = ?",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else { fail!(not_found, "Fichier introuvable") };

    let signed = match (q.exp, q.sig.as_deref()) {
        (Some(exp), Some(sig)) => exp * 1000 > now_ms() && constant_eq(&sign_file(&state, id, exp), sig),
        _ => false,
    };
    let allowed = signed
        || match &user {
            Ok(u) => match row.room_id {
                Some(room_id) => get_member(&state, room_id, u.id).await?.is_some(),
                None => row.uploader_id == u.id,
            },
            Err(_) => false,
        };
    if !allowed {
        fail!(not_found, "Fichier introuvable");
    }

    let mut file = tokio::fs::File::open(upload_dir(&state).join(&row.stored_name))
        .await
        .map_err(|_| AppError::not_found("Fichier introuvable"))?;
    let len = file.metadata().await?.len();
    // Lecture par morceaux (« Range ») : permet d'avancer dans un son ou une vidéo sans tout retélécharger.
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| parse_range(v, len));
    let inline = INLINE_TYPES.contains(&row.mime.as_str());
    let encoded: String = row
        .filename
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();

    let (status, start, count) = match range {
        Some((start, end)) => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
        None => (StatusCode::OK, 0, len),
    };
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start)).await?;
    }
    let mut builder = Response::builder().status(status).header(header::ACCEPT_RANGES, "bytes");
    if range.is_some() {
        builder = builder.header(header::CONTENT_RANGE, format!("bytes {start}-{}/{len}", start + count - 1));
    }
    Ok(builder
        .header(header::CONTENT_TYPE, if inline { row.mime.as_str() } else { "application/octet-stream" })
        .header(header::CONTENT_LENGTH, count)
        .header(
            header::CONTENT_DISPOSITION,
            format!("{}; filename*=UTF-8''{encoded}", if inline { "inline" } else { "attachment" }),
        )
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox")
        .header(header::CACHE_CONTROL, "private, max-age=86400")
        .body(Body::from_stream(ReaderStream::new(file.take(count))))
        .map_err(AppError::internal)?)
}

/// « bytes=début-fin », « bytes=début- » ou « bytes=-longueur » (une seule plage).
fn parse_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let spec = value.strip_prefix("bytes=")?;
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

fn constant_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Supprime les fichiers envoyés mais jamais rattachés à un message (après 24 h).
pub async fn clean_orphans(state: &AppState) -> AppResult<()> {
    let old: Vec<(i64, String)> = sqlx::query_as("SELECT id, stored_name FROM attachments WHERE message_id IS NULL AND scheduled_id IS NULL AND created_at < ?")
        .bind(now_ms() - 86_400_000)
        .fetch_all(&state.db)
        .await?;
    for (id, _) in &old {
        sqlx::query("DELETE FROM attachments WHERE id = ?").bind(id).execute(&state.db).await?;
    }
    remove_stored_files(state, old.into_iter().map(|(_, n)| n).collect()).await;
    Ok(())
}

#[derive(Deserialize)]
pub struct RoomFilesQuery {
    /// « images » ou « documents » ; tout sinon.
    kind: Option<String>,
    /// Pagination : fichiers d'identifiant inférieur.
    before: Option<i64>,
}

/// GET /api/rooms/{id}/files : fichiers partagés dans un salon, du plus récent au plus ancien.
pub async fn room_files(
    State(state): State<AppState>,
    user: AuthUser,
    Path(room_id): Path<i64>,
    Query(q): Query<RoomFilesQuery>,
) -> AppResult<Json<Value>> {
    super::require_member(&state, room_id, user.id).await?;
    let kind = match q.kind.as_deref() {
        Some("images") => "AND a.mime LIKE 'image/%' AND a.mime <> 'image/svg+xml'",
        Some("documents") => "AND (a.mime NOT LIKE 'image/%' OR a.mime = 'image/svg+xml')",
        _ => "",
    };
    let rows: Vec<(i64, i64, String, String, i64, i64, i64, Option<i64>, String)> = sqlx::query_as(&format!(
        "SELECT a.id, a.message_id, a.filename, a.mime, a.size, a.created_at, m.id, m.user_id, COALESCE(u.display_name, '')
         FROM attachments a
         JOIN messages m ON m.id = a.message_id
         LEFT JOIN users u ON u.id = m.user_id
         WHERE m.room_id = ? AND a.id < ? {kind}
         ORDER BY a.id DESC LIMIT 60"
    ))
    .bind(room_id)
    .bind(q.before.unwrap_or(i64::MAX))
    .fetch_all(&state.db)
    .await?;
    let files: Vec<Value> = rows
        .into_iter()
        .map(|(id, message_id, filename, mime, size, created_at, mid, uid, author)| {
            let row = AttachmentRow { id, message_id: Some(message_id), filename, mime, size };
            let mut v = attachment_json(&state, &row);
            v["createdAt"] = json!(created_at);
            v["messageId"] = json!(mid);
            v["userId"] = json!(uid);
            v["author"] = json!(author);
            v
        })
        .collect();
    Ok(Json(json!({ "files": files, "hasMore": files.len() == 60 })))
}
