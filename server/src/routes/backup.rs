//! Sauvegarde, restauration et export, depuis l'administration.
//!
//! **Sauvegarde** : une archive `.tar` (format standard, lisible par `tar -xf` ou 7-Zip) dans
//! `DATA_DIR/backups`, qui contient :
//! - `causerie-backup.json` : description (version du schéma, date, nombre de lignes) ;
//! - `db/<table>.jsonl` : chaque table, une ligne JSON par enregistrement ;
//! - `files/uploads/…`, `files/avatars/…` et `files/branding/…` : fichiers joints, photos de profil, logo et images de la personnalisation.
//!
//! Elle contient aussi des secrets (empreintes des mots de passe, secret SSO, jetons des
//! webhooks et des bots) : elle se garde comme la base de données elle-même.
//!
//! **Restauration** (déménagement d'un serveur à l'autre, ou retour en arrière) : remplace
//! TOUTES les données par celles de l'archive. Elle se fait dans une seule transaction : en cas
//! d'erreur, la base reste telle qu'elle était. L'archive doit venir de la même version de
//! Causerie (même schéma de base).
//!
//! **Export** : un canal ou un compte (RGPD), en JSON lisible.

use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::Mutex,
};

use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::Sha256;
use sqlx::{MySql, Transaction};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, BufWriter};
use tokio_util::io::ReaderStream;

use super::{ok, parse};
use crate::{
    auth::AdminUser,
    error::{AppError, AppResult},
    fail,
    model::get_room,
    state::{now_ms, AppState},
};

const MANIFEST: &str = "causerie-backup.json";
const FORMAT: &str = "causerie-backup";
/// Dossiers de DATA_DIR copiés dans l'archive.
const FILE_DIRS: [&str; 4] = ["uploads", "avatars", "branding", "emojis"];
/// Lignes insérées par requête lors d'une restauration.
const BATCH: usize = 200;

/* Tâche en cours -------------------------------------------------------------- */

#[derive(Clone)]
struct Job {
    kind: &'static str,
    started_at: i64,
    step: String,
    error: Option<String>,
    finished_at: Option<i64>,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);

pub(super) fn job_json() -> Value {
    let job = JOB.lock().unwrap().clone();
    match job {
        None => Value::Null,
        Some(j) => json!({
            "kind": j.kind, "startedAt": j.started_at, "step": j.step,
            "error": j.error, "finishedAt": j.finished_at, "running": j.finished_at.is_none(),
        }),
    }
}

/// Démarre une tâche si aucune ne tourne.
pub(super) fn start_job(kind: &'static str) -> AppResult<()> {
    let mut guard = JOB.lock().unwrap();
    if guard.as_ref().is_some_and(|j| j.finished_at.is_none()) {
        fail!(conflict, "Une sauvegarde ou une restauration est déjà en cours");
    }
    *guard = Some(Job { kind, started_at: now_ms(), step: "Démarrage".into(), error: None, finished_at: None });
    Ok(())
}

pub(super) fn step(text: impl Into<String>) {
    if let Some(j) = JOB.lock().unwrap().as_mut() {
        j.step = text.into();
    }
}

pub(super) fn finish(result: Result<String, String>) {
    if let Some(j) = JOB.lock().unwrap().as_mut() {
        j.finished_at = Some(now_ms());
        match result {
            Ok(s) => j.step = s,
            Err(e) => {
                j.step = "Échec".into();
                j.error = Some(e);
            }
        }
    }
}

/* Archive TAR (format ustar, écrit et lu sans dépendance) --------------------- */

fn tar_header(name: &str, size: u64, mtime: i64) -> AppResult<[u8; 512]> {
    let mut h = [0u8; 512];
    let bytes = name.as_bytes();
    if bytes.len() > 100 {
        return Err(AppError::internal(format!("nom trop long dans l'archive : {name}")));
    }
    h[..bytes.len()].copy_from_slice(bytes);
    let octal = |field: &mut [u8], v: u64| {
        let s = format!("{:0width$o}\0", v, width = field.len() - 1);
        field.copy_from_slice(s.as_bytes());
    };
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], (mtime / 1000).max(0) as u64);
    h[148..156].copy_from_slice(b"        ");
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|b| *b as u32).sum();
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
    Ok(h)
}

pub(super) fn padding(size: u64) -> usize {
    ((512 - (size % 512)) % 512) as usize
}

struct TarWriter {
    out: BufWriter<tokio::fs::File>,
}

impl TarWriter {
    async fn add_bytes(&mut self, name: &str, data: &[u8]) -> AppResult<()> {
        self.out.write_all(&tar_header(name, data.len() as u64, now_ms())?).await?;
        self.out.write_all(data).await?;
        self.out.write_all(&vec![0u8; padding(data.len() as u64)]).await?;
        Ok(())
    }

    async fn add_file(&mut self, name: &str, path: &FsPath) -> AppResult<()> {
        let mut file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        self.out.write_all(&tar_header(name, size, now_ms())?).await?;
        let copied = tokio::io::copy(&mut (&mut file).take(size), &mut self.out).await?;
        if copied != size {
            return Err(AppError::internal(format!("fichier modifié pendant la sauvegarde : {name}")));
        }
        self.out.write_all(&vec![0u8; padding(size)]).await?;
        Ok(())
    }

    async fn finish(mut self) -> AppResult<()> {
        self.out.write_all(&[0u8; 1024]).await?;
        self.out.flush().await?;
        self.out.get_mut().sync_all().await?;
        Ok(())
    }
}

/// En-tête lu : (nom, taille). None : fin de l'archive.
pub(super) async fn read_header<R: AsyncReadExt + Unpin>(r: &mut R) -> AppResult<Option<(String, u64)>> {
    let mut h = [0u8; 512];
    match r.read_exact(&mut h).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    if h.iter().all(|b| *b == 0) {
        return Ok(None);
    }
    let field = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(b)).trim().to_string();
    let mut name = field(&h[0..100]);
    let prefix = field(&h[345..500]);
    if &h[257..262] == b"ustar" && !prefix.is_empty() {
        name = format!("{prefix}/{name}");
    }
    let size = u64::from_str_radix(field(&h[124..136]).trim(), 8)
        .map_err(|_| AppError::bad_request("Archive illisible (taille d'un fichier)"))?;
    Ok(Some((name, size)))
}

pub(super) async fn skip<R: AsyncReadExt + Unpin>(r: &mut R, n: u64) -> AppResult<()> {
    tokio::io::copy(&mut r.take(n), &mut tokio::io::sink()).await?;
    Ok(())
}

/* Utilitaires ------------------------------------------------------------------ */

fn backup_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("backups")
}

fn export_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("exports")
}

/// Date UTC lisible pour les noms de fichiers : 20261210-143005.
pub(super) fn stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Algorithme « civil from days » (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Nom de fichier accepté dans les dossiers de sauvegarde et d'export (pas de chemin).
fn safe_name(name: &str, ext: &str) -> AppResult<String> {
    let ok = name.len() <= 100
        && name.ends_with(ext)
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.');
    if !ok {
        fail!(not_found, "Fichier introuvable");
    }
    Ok(name.to_string())
}

fn sign(state: &AppState, what: &str, exp: i64) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&state.file_key).expect("clé HMAC");
    mac.update(format!("{what}:{exp}").as_bytes());
    hex::encode(&mac.finalize().into_bytes()[..16])
}

/// Lien de téléchargement signé, valable 10 minutes (l'application ne peut pas joindre son jeton).
fn signed_link(state: &AppState, kind: &str, name: &str) -> String {
    let exp = now_ms() / 1000 + 600;
    format!("/api/downloads/{kind}/{name}?exp={exp}&sig={}", sign(state, &format!("{kind}/{name}"), exp))
}

async fn schema_version(conn: &mut sqlx::MySqlConnection) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT CAST(COALESCE(MAX(version), 0) AS SIGNED) FROM _sqlx_migrations WHERE success")
        .fetch_one(&mut *conn)
        .await?)
}

/// Tables jamais sauvegardées ni restaurées : sessions et jetons temporaires.
/// Après une restauration, chacun se reconnecte et les assistants IA sont autorisés de nouveau.
const EPHEMERAL: [&str; 4] = ["sessions", "oauth_codes", "oauth_tokens", "email_tokens"];

/// Tables de Causerie et leurs colonnes (hors suivi des migrations).
async fn tables(conn: &mut sqlx::MySqlConnection) -> AppResult<Vec<(String, Vec<String>)>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT CAST(c.TABLE_NAME AS CHAR), CAST(c.COLUMN_NAME AS CHAR)
         FROM information_schema.COLUMNS c JOIN information_schema.TABLES t
           ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME
         WHERE c.TABLE_SCHEMA = DATABASE() AND t.TABLE_TYPE = 'BASE TABLE' AND c.TABLE_NAME <> '_sqlx_migrations'
         ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (t, c) in rows {
        match out.last_mut() {
            Some((name, cols)) if *name == t => cols.push(c),
            _ => out.push((t, vec![c])),
        }
    }
    Ok(out)
}

fn ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/* Sauvegarde ------------------------------------------------------------------- */

async fn make_backup(state: AppState) -> Result<String, String> {
    let dir = backup_dir(&state);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    let name = format!("causerie-{}.tar", stamp(now_ms()));
    let partial = dir.join(format!("{name}.partiel"));
    let result = write_backup(&state, &partial).await;
    match result {
        Ok(summary) => {
            tokio::fs::rename(&partial, dir.join(&name)).await.map_err(|e| e.to_string())?;
            Ok(format!("Sauvegarde {name} terminée ({summary})"))
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&partial).await;
            Err(e.message)
        }
    }
}

async fn write_backup(state: &AppState, path: &FsPath) -> AppResult<String> {
    let file = tokio::fs::File::create(path).await?;
    let mut tar = TarWriter { out: BufWriter::with_capacity(1 << 20, file) };
    let tmp = path.with_extension("tables");
    tokio::fs::create_dir_all(&tmp).await?;

    // Une seule transaction : toutes les tables sont lues au même instant (image cohérente).
    let mut tx = state.db.begin().await?;
    let version = schema_version(&mut tx).await?;
    let list: Vec<_> = tables(&mut tx).await?.into_iter().filter(|(t, _)| !EPHEMERAL.contains(&t.as_str())).collect();
    let mut counts = Map::new();
    let mut total_rows = 0u64;
    for (table, cols) in &list {
        step(format!("Base de données : {table}"));
        let object = cols.iter().map(|c| format!("'{}', {}", c.replace('\'', "''"), ident(c))).collect::<Vec<_>>().join(", ");
        let sql = format!("SELECT CONVERT(JSON_OBJECT({object}) USING utf8mb4) FROM {}", ident(table));
        let out_path = tmp.join(format!("{table}.jsonl"));
        let mut out = BufWriter::new(tokio::fs::File::create(&out_path).await?);
        let mut n = 0u64;
        {
            let mut rows = sqlx::query_scalar::<_, String>(&sql).fetch(&mut *tx);
            while let Some(row) = rows.next().await {
                out.write_all(row?.as_bytes()).await?;
                out.write_all(b"\n").await?;
                n += 1;
            }
        }
        out.flush().await?;
        counts.insert(table.clone(), json!(n));
        total_rows += n;
    }
    tx.commit().await?;

    // Fichiers joints et photos de profil.
    step("Fichiers joints");
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for sub in FILE_DIRS {
        let src = state.config.data_dir.join(sub);
        let Ok(mut entries) = tokio::fs::read_dir(&src).await else { continue };
        while let Some(e) = entries.next_entry().await? {
            if !e.file_type().await?.is_file() {
                continue;
            }
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.starts_with('.') || fname.contains('/') || fname.contains('\\') {
                continue;
            }
            files.push((format!("files/{sub}/{fname}"), e.path()));
        }
    }

    let manifest = json!({
        "format": FORMAT,
        "formatVersion": 1,
        "schemaVersion": version,
        "createdAt": now_ms(),
        "app": env!("CARGO_PKG_VERSION"),
        "tables": counts,
        "files": files.len(),
    });
    tar.add_bytes(MANIFEST, serde_json::to_vec_pretty(&manifest).unwrap_or_default().as_slice()).await?;
    for (table, _) in &list {
        tar.add_file(&format!("db/{table}.jsonl"), &tmp.join(format!("{table}.jsonl"))).await?;
    }
    let n_files = files.len();
    for (i, (name, path)) in files.into_iter().enumerate() {
        if i % 50 == 0 {
            step(format!("Fichiers joints : {i} / {n_files}"));
        }
        // Un fichier supprimé entre-temps est simplement ignoré.
        if tokio::fs::metadata(&path).await.is_ok() {
            tar.add_file(&name, &path).await?;
        }
    }
    tar.finish().await?;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    Ok(format!("{total_rows} enregistrements, {n_files} fichiers"))
}

/// GET /api/admin/backups : archives disponibles et tâche en cours.
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let mut out = Vec::new();
    if let Ok(mut entries) = tokio::fs::read_dir(backup_dir(&state)).await {
        while let Some(e) = entries.next_entry().await? {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".tar") {
                continue;
            }
            let meta = e.metadata().await?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64);
            out.push(json!({ "name": name, "size": meta.len(), "createdAt": modified }));
        }
    }
    out.sort_by(|a, b| b["createdAt"].as_i64().cmp(&a["createdAt"].as_i64()));
    Ok(Json(json!({ "backups": out, "job": job_json() })))
}

/// POST /api/admin/backups : lance une sauvegarde (en arrière-plan).
pub async fn create(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Response> {
    start_job("backup")?;
    tokio::spawn(async move {
        let result = make_backup(state).await;
        if let Err(e) = &result {
            tracing::error!("sauvegarde : {e}");
        }
        finish(result);
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "job": job_json() }))).into_response())
}

/// DELETE /api/admin/backups/{name}
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(name): Path<String>) -> AppResult<Json<Value>> {
    let name = safe_name(&name, ".tar")?;
    tokio::fs::remove_file(backup_dir(&state).join(name)).await.map_err(|_| AppError::not_found("Archive introuvable"))?;
    Ok(ok())
}

/// GET /api/admin/backups/{name}/link : lien de téléchargement (10 minutes).
pub async fn link(State(state): State<AppState>, admin: AdminUser, Path(name): Path<String>) -> AppResult<Json<Value>> {
    let name = safe_name(&name, ".tar")?;
    super::audit::log(&state, admin.0.id, "backup.download", &name, json!({})).await;
    if tokio::fs::metadata(backup_dir(&state).join(&name)).await.is_err() {
        fail!(not_found, "Archive introuvable");
    }
    Ok(Json(json!({ "url": signed_link(&state, "backups", &name) })))
}

#[derive(Deserialize)]
pub struct Signed {
    exp: i64,
    sig: String,
}

/// GET /api/downloads/{kind}/{name}?exp=…&sig=… : téléchargement par lien signé.
pub async fn download(State(state): State<AppState>, Path((kind, name)): Path<(String, String)>, Query(q): Query<Signed>) -> AppResult<Response> {
    let (dir, ext, mime) = match kind.as_str() {
        "backups" => (backup_dir(&state), ".tar", "application/x-tar"),
        "exports" => (export_dir(&state), ".json", "application/json"),
        _ => fail!(not_found, "Fichier introuvable"),
    };
    let name = safe_name(&name, ext)?;
    let expected = sign(&state, &format!("{kind}/{name}"), q.exp);
    let valid = q.exp * 1000 > now_ms()
        && expected.len() == q.sig.len()
        && expected.bytes().zip(q.sig.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
    if !valid {
        fail!(forbidden, "Lien expiré : relancez le téléchargement depuis l'administration");
    }
    let file = tokio::fs::File::open(dir.join(&name)).await.map_err(|_| AppError::not_found("Fichier introuvable"))?;
    let len = file.metadata().await?.len();
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_LENGTH, len)
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(ReaderStream::new(file)))
        .map_err(AppError::internal)
}

/// POST /api/admin/backups/upload : dépose une archive (venant d'un autre serveur).
/// Le corps est la archive brute ; elle est écrite au fil de l'eau, sans limite de taille.
pub async fn upload(State(state): State<AppState>, _admin: AdminUser, body: Body) -> AppResult<Response> {
    let dir = backup_dir(&state);
    tokio::fs::create_dir_all(&dir).await?;
    let name = format!("importee-{}.tar", stamp(now_ms()));
    let partial = dir.join(format!("{name}.partiel"));
    let result: AppResult<u64> = async {
        let mut out = BufWriter::new(tokio::fs::File::create(&partial).await?);
        let mut stream = body.into_data_stream();
        let mut size = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| AppError::bad_request(format!("Envoi interrompu : {e}")))?;
            size += chunk.len() as u64;
            out.write_all(&chunk).await?;
        }
        out.flush().await?;
        Ok(size)
    }
    .await;
    let size = match result {
        Ok(s) => s,
        Err(e) => {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(e);
        }
    };
    // Vérifie tout de suite que c'est bien une sauvegarde de Causerie.
    if let Err(e) = read_manifest(&partial).await {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(e);
    }
    tokio::fs::rename(&partial, dir.join(&name)).await?;
    Ok((StatusCode::CREATED, Json(json!({ "name": name, "size": size }))).into_response())
}

/* Restauration ----------------------------------------------------------------- */

async fn read_manifest(path: &FsPath) -> AppResult<Value> {
    let mut r = BufReader::new(tokio::fs::File::open(path).await.map_err(|_| AppError::not_found("Archive introuvable"))?);
    let Some((name, size)) = read_header(&mut r).await? else { fail!(bad_request, "Archive vide") };
    if name != MANIFEST || size > 1_000_000 {
        fail!(bad_request, "Ce fichier n'est pas une sauvegarde de Causerie");
    }
    let mut buf = vec![0u8; size as usize];
    r.read_exact(&mut buf).await?;
    let manifest: Value = serde_json::from_slice(&buf).map_err(|_| AppError::bad_request("Description de l'archive illisible"))?;
    if manifest["format"] != FORMAT {
        fail!(bad_request, "Ce fichier n'est pas une sauvegarde de Causerie");
    }
    Ok(manifest)
}

/// Lie une valeur JSON comme paramètre SQL.
fn bind_value<'q>(
    q: sqlx::query::Query<'q, MySql, sqlx::mysql::MySqlArguments>,
    v: &Value,
) -> sqlx::query::Query<'q, MySql, sqlx::mysql::MySqlArguments> {
    match v {
        Value::Null => q.bind(None::<String>),
        Value::Bool(b) => q.bind(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => q.bind(i),
            None => q.bind(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => q.bind(s.clone()),
        other => q.bind(other.to_string()),
    }
}

async fn insert_batch(tx: &mut Transaction<'_, MySql>, table: &str, cols: &[String], rows: &[Map<String, Value>]) -> AppResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let one = format!("({})", vec!["?"; cols.len()].join(","));
    let sql = format!(
        "INSERT INTO {} ({}) VALUES {}",
        ident(table),
        cols.iter().map(|c| ident(c)).collect::<Vec<_>>().join(","),
        vec![one; rows.len()].join(",")
    );
    let mut q = sqlx::query(&sql);
    for row in rows {
        for c in cols {
            q = bind_value(q, row.get(c).unwrap_or(&Value::Null));
        }
    }
    q.execute(&mut **tx).await?;
    Ok(())
}

async fn restore_archive(state: &AppState, path: &FsPath) -> AppResult<String> {
    let manifest = read_manifest(path).await?;
    let mut conn = state.db.acquire().await?;
    let current = schema_version(&mut conn).await?;
    drop(conn);
    let from = manifest["schemaVersion"].as_i64().unwrap_or(-1);
    if from != current {
        fail!(
            bad_request,
            "Cette archive vient d'une autre version de Causerie (schéma {} ; ce serveur : {}). Installez la même version des deux côtés.",
            from,
            current
        );
    }

    // Fichiers extraits à part, mis en place seulement si tout a réussi.
    let staging = state.config.data_dir.join("restauration-en-cours");
    let _ = tokio::fs::remove_dir_all(&staging).await;
    for sub in FILE_DIRS {
        tokio::fs::create_dir_all(staging.join(sub)).await?;
    }

    let mut tx = state.db.begin().await?;
    sqlx::query("SET FOREIGN_KEY_CHECKS = 0").execute(&mut *tx).await?;
    let schema: HashMap<String, Vec<String>> = tables(&mut tx).await?.into_iter().collect();
    for table in schema.keys() {
        step(format!("Vidage : {table}"));
        sqlx::query(&format!("DELETE FROM {}", ident(table))).execute(&mut *tx).await?;
    }

    let mut r = BufReader::with_capacity(1 << 20, tokio::fs::File::open(path).await?);
    let mut rows_total = 0u64;
    let mut files_total = 0u64;
    while let Some((name, size)) = read_header(&mut r).await? {
        let pad = padding(size) as u64;
        if let Some(table) = name.strip_prefix("db/").and_then(|n| n.strip_suffix(".jsonl")) {
            let Some(cols) = schema.get(table) else {
                fail!(bad_request, "Table inconnue dans l'archive : {}", table);
            };
            step(format!("Base de données : {table}"));
            let mut lines = (&mut r).take(size).lines();
            let mut batch: Vec<Map<String, Value>> = Vec::with_capacity(BATCH);
            while let Some(line) = lines.next_line().await? {
                if line.trim().is_empty() || EPHEMERAL.contains(&table) {
                    continue;
                }
                let row: Map<String, Value> =
                    serde_json::from_str(&line).map_err(|_| AppError::bad_request(format!("Ligne illisible dans {table}")))?;
                if let Some(bad) = row.keys().find(|k| !cols.contains(k)) {
                    fail!(bad_request, "Colonne inconnue dans l'archive : {}.{}", table, bad);
                }
                batch.push(row);
                if batch.len() == BATCH {
                    insert_batch(&mut tx, table, cols, &batch).await?;
                    rows_total += batch.len() as u64;
                    batch.clear();
                }
            }
            insert_batch(&mut tx, table, cols, &batch).await?;
            rows_total += batch.len() as u64;
            skip(&mut r, pad).await?;
        } else if let Some(rest) = name.strip_prefix("files/") {
            let (sub, fname) = rest.split_once('/').unwrap_or(("", ""));
            let valid = FILE_DIRS.contains(&sub)
                && !fname.is_empty()
                && !fname.starts_with('.')
                && !fname.contains(['/', '\\', ':']);
            if !valid {
                fail!(bad_request, "Nom de fichier refusé dans l'archive : {}", name);
            }
            if files_total % 50 == 0 {
                step(format!("Fichiers joints : {files_total}"));
            }
            let mut out = BufWriter::new(tokio::fs::File::create(staging.join(sub).join(fname)).await?);
            let copied = tokio::io::copy(&mut (&mut r).take(size), &mut out).await?;
            out.flush().await?;
            if copied != size {
                fail!(bad_request, "Archive tronquée");
            }
            files_total += 1;
            skip(&mut r, pad).await?;
        } else {
            skip(&mut r, size + pad).await?;
        }
    }
    sqlx::query("SET FOREIGN_KEY_CHECKS = 1").execute(&mut *tx).await?;
    tx.commit().await?;

    // Mise en place des fichiers : les anciens dossiers sont mis de côté puis supprimés.
    step("Mise en place des fichiers");
    let old = state.config.data_dir.join(format!("avant-restauration-{}", stamp(now_ms())));
    tokio::fs::create_dir_all(&old).await?;
    for sub in FILE_DIRS {
        let live = state.config.data_dir.join(sub);
        if tokio::fs::metadata(&live).await.is_ok() {
            tokio::fs::rename(&live, old.join(sub)).await?;
        }
        tokio::fs::rename(staging.join(sub), &live).await?;
    }
    let _ = tokio::fs::remove_dir_all(&staging).await;
    let _ = tokio::fs::remove_dir_all(&old).await;
    Ok(format!("Restauration terminée ({rows_total} enregistrements, {files_total} fichiers)"))
}

#[derive(Deserialize)]
pub struct RestoreInput {
    #[serde(default)]
    confirm: String,
}

/// POST /api/admin/backups/{name}/restore : remplace toutes les données.
pub async fn restore(State(state): State<AppState>, _admin: AdminUser, Path(name): Path<String>, body: Bytes) -> AppResult<Response> {
    let input: RestoreInput = parse(&body)?;
    if input.confirm != "RESTAURER" {
        fail!(bad_request, "Confirmation manquante : tapez RESTAURER");
    }
    let name = safe_name(&name, ".tar")?;
    let path = backup_dir(&state).join(&name);
    read_manifest(&path).await?;
    start_job("restore")?;
    tokio::spawn(async move {
        let result = restore_archive(&state, &path).await.map_err(|e| e.message);
        if let Err(e) = &result {
            tracing::error!("restauration : {e}");
            let _ = tokio::fs::remove_dir_all(state.config.data_dir.join("restauration-en-cours")).await;
        } else {
            // Les sessions ne sont pas restaurées : chacun se reconnecte.
            state.hub.broadcast(&json!({ "type": "server.restored" })).await;
        }
        finish(result);
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "job": job_json() }))).into_response())
}

/* Tout effacer ------------------------------------------------------------------ */

/// Tables des conversations : canaux, messages et tout ce qui s'y rattache.
const CONVERSATION_TABLES: [&str; 18] = [
    "mentions", "reactions", "attachments", "thread_follows", "saved_messages", "link_previews", "message_edits", "drafts",
    "scheduled_messages", "reminders", "poll_votes", "poll_options", "polls", "group_rooms", "webhooks", "room_members",
    "messages", "rooms",
];

/// Colonnes d'autres tables qui pointent vers `table` (clés étrangères) : (table, colonne, peut être vide).
async fn references_to(conn: &mut sqlx::MySqlConnection, table: &str) -> AppResult<Vec<(String, String, bool)>> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT CAST(k.TABLE_NAME AS CHAR), CAST(k.COLUMN_NAME AS CHAR), CAST(c.IS_NULLABLE AS CHAR)
         FROM information_schema.KEY_COLUMN_USAGE k JOIN information_schema.COLUMNS c
           ON c.TABLE_SCHEMA = k.TABLE_SCHEMA AND c.TABLE_NAME = k.TABLE_NAME AND c.COLUMN_NAME = k.COLUMN_NAME
         WHERE k.TABLE_SCHEMA = DATABASE() AND k.REFERENCED_TABLE_NAME = ? AND k.TABLE_NAME <> ?",
    )
    .bind(table)
    .bind(table)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(|(t, c, n)| (t, c, n == "YES")).collect())
}

/// Vide un dossier de DATA_DIR ; `keep` : nom d'un fichier à garder.
async fn empty_dir(state: &AppState, sub: &str, keep: Option<&str>) {
    let dir = state.config.data_dir.join(sub);
    let Ok(mut entries) = tokio::fs::read_dir(&dir).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if keep.is_some_and(|k| entry.file_name().to_string_lossy() == k) {
            continue;
        }
        let path = entry.path();
        if entry.file_type().await.is_ok_and(|t| t.is_dir()) {
            let _ = tokio::fs::remove_dir_all(&path).await;
        } else {
            let _ = tokio::fs::remove_file(&path).await;
        }
    }
}

/// Efface les données. `mode` : « conversations » (canaux, messages, fichiers), « comptes » (en plus : tous les
/// comptes sauf `admin_id`, les équipes et les invitations) ou « tout » (retour à un Causerie neuf, réglages compris).
async fn wipe_data(state: &AppState, mode: &str, admin_id: i64) -> AppResult<String> {
    let mut tx = state.db.begin().await?;
    let schema: HashMap<String, Vec<String>> = tables(&mut tx).await?.into_iter().collect();
    sqlx::query("SET FOREIGN_KEY_CHECKS = 0").execute(&mut *tx).await?;
    let mut deleted = 0u64;

    if mode == "tout" {
        for table in schema.keys() {
            step(format!("Vidage : {table}"));
            // Les rôles d'origine sont créés à l'installation : on les garde, tels qu'ils sont.
            let sql = if table == "roles" { "DELETE FROM `roles` WHERE NOT builtin".to_string() } else { format!("DELETE FROM {}", ident(table)) };
            deleted += sqlx::query(&sql).execute(&mut *tx).await?.rows_affected();
        }
    } else {
        // Ce qui pointe vers un canal ou un message depuis une autre table : détaché, ou supprimé si la colonne est obligatoire.
        for parent in ["rooms", "messages"] {
            for (table, column, nullable) in references_to(&mut tx, parent).await? {
                if CONVERSATION_TABLES.contains(&table.as_str()) {
                    continue;
                }
                let sql = if nullable {
                    format!("UPDATE {} SET {} = NULL", ident(&table), ident(&column))
                } else {
                    format!("DELETE FROM {}", ident(&table))
                };
                sqlx::query(&sql).execute(&mut *tx).await?;
            }
        }
        for table in CONVERSATION_TABLES.iter().filter(|t| schema.contains_key(**t)) {
            step(format!("Vidage : {table}"));
            deleted += sqlx::query(&format!("DELETE FROM {}", ident(table))).execute(&mut *tx).await?.rows_affected();
        }
        // Les invitations ne font plus entrer dans des canaux disparus ; les équipes oublient leur ancien canal.
        sqlx::query("UPDATE invites SET room_ids = ''").execute(&mut *tx).await?;
        if schema.get("user_groups").is_some_and(|c| c.iter().any(|x| x == "legacy_room")) {
            sqlx::query("UPDATE user_groups SET legacy_room = NULL").execute(&mut *tx).await?;
        }
        if mode == "comptes" {
            step("Suppression des comptes");
            for (table, column, nullable) in references_to(&mut tx, "users").await? {
                let sql = if nullable {
                    format!("UPDATE {t} SET {c} = NULL WHERE {c} <> ?", t = ident(&table), c = ident(&column))
                } else {
                    format!("DELETE FROM {t} WHERE {c} <> ?", t = ident(&table), c = ident(&column))
                };
                sqlx::query(&sql).bind(admin_id).execute(&mut *tx).await?;
            }
            for table in ["invites", "group_members", "user_groups"] {
                // Les équipes n'ont plus de membres ni de canaux : elles partent avec les comptes.
                sqlx::query(&format!("DELETE FROM {}", ident(table))).execute(&mut *tx).await?;
            }
            deleted += sqlx::query("DELETE FROM users WHERE id <> ?").bind(admin_id).execute(&mut *tx).await?.rows_affected();
        }
    }
    sqlx::query("SET FOREIGN_KEY_CHECKS = 1").execute(&mut *tx).await?;
    let my_avatar: Option<String> = if mode == "comptes" {
        sqlx::query_scalar("SELECT avatar FROM users WHERE id = ?").bind(admin_id).fetch_optional(&mut *tx).await?.flatten()
    } else {
        None
    };
    tx.commit().await?;

    step("Suppression des fichiers");
    empty_dir(state, "uploads", None).await;
    empty_dir(state, "previews", None).await;
    match mode {
        "comptes" => empty_dir(state, "avatars", my_avatar.as_deref()).await,
        "tout" => {
            for sub in ["avatars", "branding", "emojis"] {
                empty_dir(state, sub, None).await;
            }
        }
        _ => {}
    }
    if let Err(e) = super::roles::load(state).await {
        tracing::warn!("rôles : {}", e.message);
    }
    Ok(format!("Effacement terminé ({deleted} enregistrements supprimés)"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WipeInput {
    /// conversations | comptes | tout
    mode: String,
    #[serde(default)]
    confirm: String,
    /// Faire d'abord une sauvegarde complète (recommandé).
    #[serde(default = "yes")]
    backup_first: bool,
}

fn yes() -> bool {
    true
}

/// POST /api/admin/wipe : efface les conversations, les comptes ou tout. Irréversible sans sauvegarde.
pub async fn wipe(State(state): State<AppState>, AdminUser(admin): AdminUser, body: Bytes) -> AppResult<Response> {
    let input: WipeInput = parse(&body)?;
    if !["conversations", "comptes", "tout"].contains(&input.mode.as_str()) {
        fail!(bad_request, "Choix inconnu");
    }
    if input.confirm != "EFFACER" {
        fail!(bad_request, "Confirmation manquante : tapez EFFACER");
    }
    start_job("wipe")?;
    tracing::warn!("effacement « {} » demandé par {} (sauvegarde préalable : {})", input.mode, admin.username, input.backup_first);
    super::audit::log(&state, admin.id, "data.wipe", &input.mode, json!({ "backupFirst": input.backup_first })).await;
    tokio::spawn(async move {
        let result: Result<String, String> = async {
            let mut saved = String::new();
            if input.backup_first {
                step("Sauvegarde préalable");
                saved = format!("{}. ", make_backup(state.clone()).await.map_err(|e| format!("Sauvegarde préalable impossible, rien n'a été effacé : {e}"))?);
            }
            let done = wipe_data(&state, &input.mode, admin.id).await.map_err(|e| e.message)?;
            Ok(format!("{saved}{done}"))
        }
        .await;
        match &result {
            Ok(summary) => {
                tracing::warn!("effacement « {} » : {summary}", input.mode);
                // Chaque page ouverte se recharge : canaux et comptes ont changé sous elle.
                state.hub.broadcast(&json!({ "type": "server.restored" })).await;
            }
            Err(e) => tracing::error!("effacement « {} » : {e}", input.mode),
        }
        finish(result);
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "job": job_json() }))).into_response())
}

/* Export ----------------------------------------------------------------------- */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportInput {
    kind: String,
    id: i64,
}

/// POST /api/admin/exports : exporte un canal ou un compte en JSON ; renvoie un lien.
pub async fn export(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: ExportInput = parse(&body)?;
    let dir = export_dir(&state);
    tokio::fs::create_dir_all(&dir).await?;
    // Les exports de plus d'un jour sont supprimés : ils contiennent des données personnelles.
    if let Ok(mut entries) = tokio::fs::read_dir(&dir).await {
        while let Some(e) = entries.next_entry().await? {
            let old = e.metadata().await.ok().and_then(|m| m.modified().ok()).and_then(|m| m.elapsed().ok());
            if old.is_some_and(|d| d.as_secs() > 86_400) {
                let _ = tokio::fs::remove_file(e.path()).await;
            }
        }
    }
    let (name, data) = match input.kind.as_str() {
        "room" => export_room(&state, input.id).await?,
        "user" => export_user(&state, input.id).await?,
        _ => fail!(bad_request, "Type d'export inconnu"),
    };
    let bytes = serde_json::to_vec_pretty(&data).map_err(AppError::internal)?;
    tokio::fs::write(dir.join(&name), &bytes).await?;
    Ok(Json(json!({ "url": signed_link(&state, "exports", &name), "name": name, "size": bytes.len() })))
}

#[derive(sqlx::FromRow)]
struct ExportMessage {
    id: i64,
    room_id: i64,
    parent_id: Option<i64>,
    body: String,
    created_at: i64,
    edited_at: Option<i64>,
    user_id: Option<i64>,
    author: Option<String>,
    bot_name: Option<String>,
}

async fn messages_json(state: &AppState, rows: Vec<ExportMessage>) -> AppResult<Vec<Value>> {
    let mut files: HashMap<i64, Vec<Value>> = HashMap::new();
    for chunk in rows.chunks(500) {
        let ids: Vec<i64> = chunk.iter().map(|r| r.id).collect();
        let sql = format!(
            "SELECT message_id, filename, mime, size FROM attachments WHERE message_id IN ({})",
            crate::model::placeholders(ids.len())
        );
        let mut q = sqlx::query_as::<_, (i64, String, String, i64)>(&sql);
        for id in &ids {
            q = q.bind(id);
        }
        for (mid, filename, mime, size) in q.fetch_all(&state.db).await? {
            files.entry(mid).or_default().push(json!({ "filename": filename, "mime": mime, "size": size }));
        }
    }
    Ok(rows
        .into_iter()
        .map(|r| {
            json!({
                "id": r.id,
                "roomId": r.room_id,
                "threadId": r.parent_id,
                "author": r.author.or(r.bot_name),
                "authorId": r.user_id,
                "body": r.body,
                "createdAt": r.created_at,
                "editedAt": r.edited_at,
                "attachments": files.remove(&r.id).unwrap_or_default(),
            })
        })
        .collect())
}

const EXPORT_SELECT: &str = "SELECT m.id, m.room_id, m.parent_id, m.body, m.created_at, m.edited_at, m.user_id,
    u.username AS author, m.bot_name FROM messages m LEFT JOIN users u ON u.id = m.user_id";

async fn export_room(state: &AppState, room_id: i64) -> AppResult<(String, Value)> {
    let Some(room) = get_room(state, room_id).await? else { fail!(not_found, "Canal introuvable") };
    let members: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT u.username, u.display_name, rm.role FROM room_members rm JOIN users u ON u.id = rm.user_id WHERE rm.room_id = ? ORDER BY u.username",
    )
    .bind(room_id)
    .fetch_all(&state.db)
    .await?;
    let rows: Vec<ExportMessage> = sqlx::query_as(&format!("{EXPORT_SELECT} WHERE m.room_id = ? ORDER BY m.id"))
        .bind(room_id)
        .fetch_all(&state.db)
        .await?;
    let label = room.name.clone().unwrap_or_else(|| format!("conversation-{room_id}"));
    let slug: String = label.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let name = format!("canal-{slug}-{}.json", stamp(now_ms()));
    Ok((
        name,
        json!({
            "export": "room",
            "exportedAt": now_ms(),
            "room": { "id": room.id, "type": room.kind, "name": room.name, "topic": room.topic, "createdAt": room.created_at },
            "members": members.into_iter().map(|(u, d, r)| json!({ "username": u, "displayName": d, "role": r })).collect::<Vec<_>>(),
            "messages": messages_json(state, rows).await?,
        }),
    ))
}

async fn export_user(state: &AppState, user_id: i64) -> AppResult<(String, Value)> {
    let Some(u) = crate::model::get_user(state, user_id).await? else { fail!(not_found, "Utilisateur introuvable") };
    let prefs = super::account::get_prefs(state, user_id).await?;
    let rooms: Vec<(i64, String, Option<String>, String, i64)> = sqlx::query_as(
        "SELECT r.id, r.type, r.name, rm.role, rm.joined_at FROM room_members rm JOIN rooms r ON r.id = rm.room_id WHERE rm.user_id = ?",
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await?;
    let rows: Vec<ExportMessage> = sqlx::query_as(&format!("{EXPORT_SELECT} WHERE m.user_id = ? ORDER BY m.id"))
        .bind(user_id)
        .fetch_all(&state.db)
        .await?;
    let reactions: Vec<(i64, String)> =
        sqlx::query_as("SELECT message_id, CONVERT(emoji USING utf8mb4) FROM reactions WHERE user_id = ?").bind(user_id).fetch_all(&state.db).await?;
    let name = format!("compte-{}-{}.json", u.username.replace(|c: char| !c.is_ascii_alphanumeric(), "-"), stamp(now_ms()));
    Ok((
        name,
        json!({
            "export": "user",
            "exportedAt": now_ms(),
            "account": {
                "id": u.id, "username": u.username, "displayName": u.display_name, "email": u.email,
                "role": u.role, "createdAt": u.created_at, "status": u.status, "statusText": u.status_text,
                "preferences": prefs,
            },
            "rooms": rooms.into_iter().map(|(id, t, n, role, joined)| json!({ "id": id, "type": t, "name": n, "role": role, "joinedAt": joined })).collect::<Vec<_>>(),
            "messages": messages_json(state, rows).await?,
            "reactions": reactions.into_iter().map(|(m, e)| json!({ "messageId": m, "emoji": e })).collect::<Vec<_>>(),
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_lisible() {
        assert_eq!(stamp(0), "19700101-000000");
        // 10 décembre 2026, 14:30:05 UTC
        assert_eq!(stamp(1_796_913_005_000), "20261210-143005");
    }

    #[test]
    fn entete_tar() {
        let h = tar_header("db/users.jsonl", 1234, 0).unwrap();
        assert_eq!(&h[..14], b"db/users.jsonl");
        assert_eq!(&h[124..136], b"00000002322\0");
        let sum: u32 = h.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { *b as u32 }).sum();
        assert_eq!(u32::from_str_radix(std::str::from_utf8(&h[148..154]).unwrap(), 8).unwrap(), sum);
    }

    #[test]
    fn noms_refuses() {
        assert!(safe_name("../x.tar", ".tar").is_err());
        assert!(safe_name("a/b.tar", ".tar").is_err());
        assert!(safe_name("causerie-20261210-143005.tar", ".tar").is_ok());
    }
}
