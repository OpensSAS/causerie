//! Import depuis Rocket.Chat, à partir d'un export de sa base MongoDB (`mongodump`).
//!
//! L'administrateur dépose le dossier produit par `mongodump`, mis dans une archive `.tar`
//! (non compressée). On y lit :
//! - `users` : les comptes. Les mots de passe sont gardés : Rocket.Chat stocke
//!   bcrypt(SHA-256(mot de passe)), que Causerie sait vérifier ; à la première connexion, ils
//!   sont convertis au format de Causerie (Argon2) ;
//! - `rocketchat_room` et `rocketchat_subscription` : canaux, groupes privés, messages directs
//!   et leurs membres (avec propriétaires, modérateurs et position de lecture) ;
//! - `rocketchat_message` : les messages, avec fils, réactions, épingles, favoris et mentions ;
//! - `rocketchat_uploads` (+ `.files` / `.chunks`, le stockage « GridFS » dans la base) : les
//!   fichiers joints. Ceux rangés ailleurs (disque du serveur, S3…) ne sont pas dans l'export :
//!   le message porte alors la mention « fichier non récupéré ».
//!
//! L'import se fait seulement dans un Causerie sans aucun message, en une seule transaction : en
//! cas d'erreur, rien n'est importé. Un compte Rocket.Chat qui porte l'identifiant d'un compte
//! Causerie existant (l'administrateur, en général) est relié à ce compte.

use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    path::{Path as FsPath, PathBuf},
    sync::Mutex,
};

use axum::{
    body::Body,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use futures_util::StreamExt;
use rand::RngCore;
use serde_json::{json, Value};
use sqlx::{MySql, Transaction};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader, BufWriter};

use super::{
    backup::{finish, job_json, padding, read_header, skip, stamp, start_job, step},
    publish::MAX_BODY_CHARS,
};
use crate::{
    auth::AdminUser,
    bson::{Bson, Reader},
    error::AppResult,
    fail,
    state::{now_ms, AppState},
};

/// Collections lues dans l'export.
const WANTED: [&str; 9] = [
    "users",
    "rocketchat_room",
    "rocketchat_subscription",
    "rocketchat_message",
    "rocketchat_uploads",
    "rocketchat_uploads.files",
    "rocketchat_uploads.chunks",
    "fs.files",
    "fs.chunks",
];

/// Compte rendu du dernier import.
static REPORT: Mutex<Option<Value>> = Mutex::new(None);

type R<T> = Result<T, String>;

fn e(err: impl Display) -> String {
    err.to_string()
}

fn import_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("import")
}

async fn has_messages(state: &AppState) -> AppResult<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages").fetch_one(&state.db).await?;
    Ok(n > 0)
}

pub async fn status(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let report = REPORT.lock().unwrap().clone();
    Ok(Json(json!({ "job": job_json(), "report": report, "possible": !has_messages(&state).await? })))
}

pub async fn upload(State(state): State<AppState>, admin: AdminUser, body: Body) -> AppResult<Response> {
    if has_messages(&state).await? {
        fail!(conflict, "Causerie contient déjà des messages : l'import de Rocket.Chat se fait seulement sur un Causerie neuf");
    }
    start_job("import")?;
    step("Réception de l'archive");
    let dir = import_dir(&state);
    let path = dir.join(format!("rocketchat-{}.tar", stamp(now_ms())));
    let received: R<()> = async {
        tokio::fs::create_dir_all(&dir).await.map_err(e)?;
        let mut out = BufWriter::new(tokio::fs::File::create(&path).await.map_err(e)?);
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| format!("Envoi interrompu : {err}"))?;
            out.write_all(&chunk).await.map_err(e)?;
        }
        out.flush().await.map_err(e)
    }
    .await;
    if let Err(err) = received {
        let _ = tokio::fs::remove_file(&path).await;
        finish(Err(err.clone()));
        fail!(bad_request, "{err}");
    }

    let admin_id = admin.0.id;
    tokio::spawn(async move {
        let tmp = import_dir(&state).join("extraction");
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        let result = import(&state, &path, &tmp, admin_id).await;
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        let _ = tokio::fs::remove_file(&path).await;
        match result {
            Ok(report) => {
                let summary = format!(
                    "Import terminé : {} comptes, {} salons, {} messages, {} fichiers",
                    report["users"]["created"], report["rooms"]["created"], report["messages"]["imported"], report["files"]["imported"]
                );
                *REPORT.lock().unwrap() = Some(report);
                // Les fenêtres ouvertes se rechargent pour afficher les données importées.
                state.hub.broadcast(&json!({ "type": "server.restored" })).await;
                finish(Ok(summary));
            }
            Err(err) => {
                tracing::warn!("import Rocket.Chat : {err}");
                finish(Err(err));
            }
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))).into_response())
}

/* Extraction de l'archive ---------------------------------------------------------- */

/// Copie les collections utiles dans `tmp` et renvoie le dossier de la base Rocket.Chat.
async fn extract(tar: &FsPath, tmp: &FsPath) -> R<PathBuf> {
    let mut r = BufReader::new(tokio::fs::File::open(tar).await.map_err(e)?);
    let mut dirs: HashMap<String, (PathBuf, HashSet<String>)> = HashMap::new();
    let mut gzip = false;
    while let Some((name, size)) = read_header(&mut r).await.map_err(|err| err.message)? {
        let pad = padding(size) as u64;
        let base = name.rsplit('/').next().unwrap_or(&name).to_string();
        let parent = name[..name.len() - base.len()].to_string();
        gzip |= base.ends_with(".bson.gz");
        let collection = base.strip_suffix(".bson").filter(|c| WANTED.contains(c) && !base.starts_with("._"));
        let Some(collection) = collection else {
            skip(&mut r, size + pad).await.map_err(|err| err.message)?;
            continue;
        };
        let count = dirs.len();
        let (dir, found) = dirs.entry(parent).or_insert_with(|| (tmp.join(format!("base{count}")), HashSet::new()));
        tokio::fs::create_dir_all(&*dir).await.map_err(e)?;
        let mut out = BufWriter::new(tokio::fs::File::create(dir.join(&base)).await.map_err(e)?);
        let copied = tokio::io::copy(&mut (&mut r).take(size), &mut out).await.map_err(e)?;
        if copied != size {
            return Err("Archive tronquée".into());
        }
        out.flush().await.map_err(e)?;
        found.insert(collection.to_string());
        skip(&mut r, pad).await.map_err(|err| err.message)?;
    }
    let base = dirs.into_values().find(|(_, found)| found.contains("rocketchat_message") && found.contains("users"));
    match base {
        Some((dir, _)) => Ok(dir),
        None if gzip => Err("Cet export est compressé : relancez mongodump sans l'option --gzip".into()),
        None => Err("Aucune base Rocket.Chat dans cette archive (fichiers users.bson et rocketchat_message.bson introuvables)".into()),
    }
}

/* Nettoyage des noms ------------------------------------------------------------------ */

pub(super) fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Identifiant Causerie : lettres sans accent, chiffres, . _ - (2 à 32 caractères).
pub(super) fn clean_username(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
        .take(32)
        .collect();
    while s.len() < 2 {
        s.push('_');
    }
    s
}

/// Nom de salon Causerie : minuscules, sans espaces (1 à 40 caractères).
pub(super) fn clean_room_name(raw: &str) -> String {
    let s: String = raw
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' })
        .take(40)
        .collect();
    if s.is_empty() {
        "salon".into()
    } else {
        s
    }
}

/// Ajoute -2, -3… tant que le nom est pris (comparaison sans casse).
pub(super) fn unique(base: &str, max: usize, taken: &mut HashSet<String>) -> String {
    let mut name = base.to_string();
    let mut n = 2;
    while taken.contains(&name.to_lowercase()) {
        let suffix = format!("-{n}");
        name = format!("{}{suffix}", truncate(base, max - suffix.len()));
        n += 1;
    }
    taken.insert(name.to_lowercase());
    name
}

/// Réactions : Rocket.Chat les note avec des codes (« :thumbsup: ») ; Causerie, en émojis.
pub(super) fn emoji(code: &str) -> Option<String> {
    const MAP: &[(&str, &str)] = &[
        ("+1", "👍"), ("thumbsup", "👍"), ("-1", "👎"), ("thumbsdown", "👎"), ("heart", "❤️"), ("joy", "😂"),
        ("smile", "😄"), ("smiley", "😃"), ("grinning", "😀"), ("laughing", "😆"), ("wink", "😉"), ("blush", "😊"),
        ("slight_smile", "🙂"), ("slightly_smiling_face", "🙂"), ("heart_eyes", "😍"), ("thinking", "🤔"),
        ("thinking_face", "🤔"), ("cry", "😢"), ("sob", "😭"), ("open_mouth", "😮"), ("astonished", "😲"),
        ("rage", "😡"), ("angry", "😠"), ("tada", "🎉"), ("clap", "👏"), ("pray", "🙏"), ("ok_hand", "👌"),
        ("muscle", "💪"), ("fire", "🔥"), ("eyes", "👀"), ("rocket", "🚀"), ("100", "💯"), ("star", "⭐"),
        ("white_check_mark", "✅"), ("heavy_check_mark", "✔️"), ("x", "❌"), ("warning", "⚠️"), ("wave", "👋"),
        ("raised_hands", "🙌"), ("sweat_smile", "😅"), ("rofl", "🤣"), ("upside_down", "🙃"), ("sunglasses", "😎"),
        ("confused", "😕"), ("neutral_face", "😐"), ("scream", "😱"), ("party", "🥳"), ("partying_face", "🥳"),
        ("coffee", "☕"), ("beer", "🍺"), ("point_up", "☝️"), ("question", "❓"), ("exclamation", "❗"),
    ];
    let key = code.trim_matches(':');
    if let Some((_, e)) = MAP.iter().find(|(k, _)| *k == key) {
        return Some((*e).to_string());
    }
    // Code inconnu : gardé tel quel s'il tient (16 caractères, sans espace).
    (code.chars().count() <= 16 && !code.chars().any(char::is_whitespace) && !code.is_empty()).then(|| code.to_string())
}

/* Import ------------------------------------------------------------------------------- */

struct Upload {
    name: String,
    mime: String,
    user: Option<String>,
    ts: Option<i64>,
}

struct Msg {
    rc_id: String,
    room: i64,
    ts: i64,
    user: Option<i64>,
    author_name: Option<String>,
    body: String,
    tmid: Option<String>,
    edited: Option<i64>,
    files: Vec<(String, String)>,
    reactions: Vec<(String, Vec<String>)>,
    pinned: Option<(i64, Option<i64>)>,
    starred: Vec<i64>,
    mentions: Vec<i64>,
}

fn add_file(files: &mut Vec<(String, String)>, id: String, name: &str) {
    // Les miniatures d'images sont des fichiers à part (« thumb-… ») : inutiles ici.
    if !name.starts_with("thumb-") && !files.iter().any(|(f, _)| *f == id) {
        files.push((id, name.to_string()));
    }
}

/// Exécute une requête multi-lignes : `INSERT … VALUES (?,…),(?,…)`.
macro_rules! insert_rows {
    ($tx:expr, $head:expr, $width:expr, $rows:expr, |$q:ident, $row:ident| $bind:expr) => {{
        for chunk in $rows.chunks(400) {
            let one = format!("({})", vec!["?"; $width].join(","));
            let sql = format!("{} VALUES {}", $head, vec![one; chunk.len()].join(","));
            let mut $q = sqlx::query(&sql);
            for $row in chunk {
                $q = $bind;
            }
            $q.execute(&mut **$tx).await.map_err(e)?;
        }
    }};
}

async fn import(state: &AppState, tar: &FsPath, tmp: &FsPath, admin_id: i64) -> R<Value> {
    step("Lecture de l'archive");
    let dir = extract(tar, tmp).await?;
    let mut written: Vec<PathBuf> = Vec::new();
    let mut tx = state.db.begin().await.map_err(e)?;
    let result = import_data(state, &dir, admin_id, &mut tx, &mut written).await;
    match result {
        Ok(report) => {
            step("Enregistrement");
            tx.commit().await.map_err(e)?;
            Ok(report)
        }
        Err(err) => {
            drop(tx);
            for path in written {
                let _ = tokio::fs::remove_file(path).await;
            }
            Err(err)
        }
    }
}

async fn import_data(
    state: &AppState,
    dir: &FsPath,
    admin_id: i64,
    tx: &mut Transaction<'static, MySql>,
    written: &mut Vec<PathBuf>,
) -> R<Value> {
    // Revérifié dans la transaction : rien n'a été écrit entre-temps.
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages").fetch_one(&mut **tx).await.map_err(e)?;
    if n > 0 {
        return Err("Causerie contient déjà des messages".into());
    }
    let now = now_ms();
    let mut warnings: Vec<String> = Vec::new();

    /* Comptes */
    step("Comptes");
    let existing: Vec<(i64, String, Option<String>)> =
        sqlx::query_as("SELECT id, username, email FROM users").fetch_all(&mut **tx).await.map_err(e)?;
    let mut taken_names: HashSet<String> = existing.iter().map(|u| u.1.to_lowercase()).collect();
    let mut taken_emails: HashSet<String> = existing.iter().filter_map(|u| u.2.as_ref().map(|m| m.to_lowercase())).collect();
    let by_name: HashMap<String, i64> = existing.iter().map(|u| (u.1.to_lowercase(), u.0)).collect();
    let mut users: HashMap<String, i64> = HashMap::new(); // id Rocket.Chat → id Causerie
    let mut by_rc_name: HashMap<String, i64> = HashMap::new(); // identifiant Rocket.Chat → id Causerie
    let (mut created_users, mut with_password, mut linked) = (0, 0, Vec::new());
    let mut rd = Reader::open(&dir.join("users.bson")).await?;
    while let Some(d) = rd.next().await? {
        let (Some(rc_id), Some(rc_name)) = (d.id("_id"), d.text("username")) else { continue };
        if let Some(&id) = by_name.get(&rc_name.to_lowercase()) {
            users.insert(rc_id, id);
            by_rc_name.insert(rc_name.to_lowercase(), id);
            linked.push(rc_name.to_string());
            continue;
        }
        let kind = d.str("type").unwrap_or("user");
        if !matches!(kind, "user" | "bot" | "app") {
            continue;
        }
        let bot = kind != "user";
        let name = unique(&clean_username(rc_name), 32, &mut taken_names);
        if name != rc_name {
            warnings.push(format!("Compte « {rc_name} » renommé « {name} »"));
        }
        let display = truncate(d.text("name").unwrap_or(rc_name), 64);
        let admin = !bot && d.arr("roles").iter().any(|r| r.as_str() == Some("admin"));
        let active = d.bool("active").unwrap_or(true);
        let hash = if bot {
            "!bot".to_string()
        } else {
            let bcrypt = d.doc("services").and_then(|s| s.doc("password")).and_then(|p| p.text("bcrypt"));
            match bcrypt {
                Some(h) if h.starts_with("$2") => {
                    with_password += 1;
                    h.to_string()
                }
                // Sans mot de passe (LDAP, connexion externe…) : « mot de passe oublié » ou l'administrateur en donnera un.
                _ => "*rocketchat".to_string(),
            }
        };
        let mail = d.arr("emails").first().and_then(Bson::as_doc);
        let email = mail
            .and_then(|m| m.text("address"))
            .map(str::to_lowercase)
            .filter(|m| m.len() <= 255 && m.contains('@') && !taken_emails.contains(m));
        if let Some(m) = &email {
            taken_emails.insert(m.clone());
        }
        let verified = mail.and_then(|m| m.bool("verified")).unwrap_or(false);
        let id = sqlx::query(
            "INSERT INTO users (username, display_name, password_hash, role, disabled, created_at, email, email_verified, bot)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&name)
        .bind(&display)
        .bind(&hash)
        .bind(if admin { "admin" } else { "user" })
        .bind(!active)
        .bind(d.date("createdAt").unwrap_or(now))
        .bind(&email)
        .bind(email.is_some() && verified)
        .bind(bot)
        .execute(&mut **tx)
        .await
        .map_err(e)?
        .last_insert_id() as i64;
        users.insert(rc_id, id);
        by_rc_name.insert(rc_name.to_lowercase(), id);
        created_users += 1;
    }

    /* Salons */
    step("Salons");
    let pre_rooms: HashMap<String, i64> = sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM rooms WHERE name IS NOT NULL")
        .fetch_all(&mut **tx)
        .await
        .map_err(e)?
        .into_iter()
        .map(|(id, name)| (name.to_lowercase(), id))
        .collect();
    let mut taken_rooms: HashSet<String> = pre_rooms.keys().cloned().collect();
    let mut rooms: HashMap<String, i64> = HashMap::new();
    let (mut created_rooms, mut dms, mut merged, mut skipped_rooms) = (0, 0, 0, 0);
    let mut rd = Reader::open(&dir.join("rocketchat_room.bson")).await?;
    while let Some(d) = rd.next().await? {
        let Some(rid) = d.id("_id") else { continue };
        let created_by = d.doc("u").and_then(|u| u.id("_id")).and_then(|u| users.get(&u).copied());
        let ts = d.date("ts").unwrap_or(now);
        match d.str("t") {
            Some(t @ ("c" | "p")) => {
                let raw = d.text("fname").or_else(|| d.text("name")).unwrap_or("salon");
                let base = clean_room_name(raw);
                if let Some(&id) = pre_rooms.get(&base) {
                    rooms.insert(rid, id);
                    merged += 1;
                    continue;
                }
                let name = unique(&base, 40, &mut taken_rooms);
                if name != raw {
                    warnings.push(format!("Salon « {raw} » renommé « {name} »"));
                }
                let topic = truncate(d.text("topic").or_else(|| d.text("description")).unwrap_or(""), 250);
                let id = sqlx::query(
                    "INSERT INTO rooms (type, name, topic, created_by, created_at, read_only, archived) VALUES (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(if t == "c" { "public" } else { "private" })
                .bind(&name)
                .bind(&topic)
                .bind(created_by)
                .bind(ts)
                .bind(d.bool("ro").unwrap_or(false))
                .bind(d.bool("archived").unwrap_or(false))
                .execute(&mut **tx)
                .await
                .map_err(e)?
                .last_insert_id() as i64;
                rooms.insert(rid, id);
                created_rooms += 1;
            }
            Some("d") => {
                let mut ids: Vec<i64> = d.arr("uids").iter().filter_map(Bson::as_id).filter_map(|u| users.get(&u).copied()).collect();
                if ids.is_empty() {
                    ids = d
                        .arr("usernames")
                        .iter()
                        .filter_map(Bson::as_str)
                        .filter_map(|n| by_rc_name.get(&n.to_lowercase()).copied())
                        .collect();
                }
                ids.sort_unstable();
                ids.dedup();
                if ids.is_empty() {
                    skipped_rooms += 1;
                    continue;
                }
                let key = if ids.len() == 1 {
                    format!("{0}:{0}", ids[0])
                } else {
                    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(":")
                };
                let id = if ids.len() > 10 || key.len() > 48 {
                    // Trop de participants pour un message direct de Causerie : groupe privé.
                    let name = unique("conversation", 40, &mut taken_rooms);
                    warnings.push(format!("Message direct à {} personnes importé comme groupe privé « {name} »", ids.len()));
                    sqlx::query("INSERT INTO rooms (type, name, created_by, created_at) VALUES ('private', ?, ?, ?)")
                        .bind(&name)
                        .bind(created_by)
                        .bind(ts)
                        .execute(&mut **tx)
                        .await
                        .map_err(e)?
                        .last_insert_id() as i64
                } else {
                    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE dm_key = ?")
                        .bind(&key)
                        .fetch_optional(&mut **tx)
                        .await
                        .map_err(e)?;
                    match found {
                        Some(id) => id,
                        None => sqlx::query("INSERT INTO rooms (type, dm_key, created_by, created_at) VALUES ('dm', ?, ?, ?)")
                            .bind(&key)
                            .bind(created_by)
                            .bind(ts)
                            .execute(&mut **tx)
                            .await
                            .map_err(e)?
                            .last_insert_id() as i64,
                    }
                };
                for uid in &ids {
                    sqlx::query("INSERT IGNORE INTO room_members (room_id, user_id, role, joined_at) VALUES (?, ?, 'member', ?)")
                        .bind(id)
                        .bind(uid)
                        .bind(ts)
                        .execute(&mut **tx)
                        .await
                        .map_err(e)?;
                }
                rooms.insert(rid, id);
                dms += 1;
            }
            // Livechat, appels… : sans équivalent dans Causerie.
            _ => skipped_rooms += 1,
        }
    }

    /* Membres */
    step("Membres des salons");
    let mut last_seen: Vec<(i64, i64, i64)> = Vec::new();
    let mut members = 0;
    let mut rd = Reader::open(&dir.join("rocketchat_subscription.bson")).await?;
    while let Some(d) = rd.next().await? {
        let room = d.id("rid").and_then(|r| rooms.get(&r).copied());
        let user = d.doc("u").and_then(|u| u.id("_id")).and_then(|u| users.get(&u).copied());
        let (Some(room), Some(user)) = (room, user) else { continue };
        let roles: Vec<&str> = d.arr("roles").iter().filter_map(Bson::as_str).collect();
        let role = if roles.contains(&"owner") {
            "owner"
        } else if roles.contains(&"moderator") {
            "moderator"
        } else {
            "member"
        };
        sqlx::query(
            "INSERT INTO room_members (room_id, user_id, role, joined_at) VALUES (?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE role = IF(role = 'member', VALUES(role), role)",
        )
        .bind(room)
        .bind(user)
        .bind(role)
        .bind(d.date("ts").unwrap_or(now))
        .execute(&mut **tx)
        .await
        .map_err(e)?;
        members += 1;
        if let Some(ls) = d.date("ls") {
            last_seen.push((room, user, ls));
        }
    }

    /* Fichiers : description, puis contenu (GridFS) */
    step("Fichiers joints");
    let mut uploads: HashMap<String, Upload> = HashMap::new();
    if let Ok(mut rd) = Reader::open(&dir.join("rocketchat_uploads.bson")).await {
        while let Some(d) = rd.next().await? {
            let Some(id) = d.id("_id") else { continue };
            uploads.insert(
                id,
                Upload {
                    name: d.text("name").unwrap_or("fichier").to_string(),
                    mime: d.text("type").unwrap_or("").to_string(),
                    user: d.id("userId"),
                    ts: d.date("uploadedAt"),
                },
            );
        }
    }
    let mut grid: HashMap<String, (i64, i64)> = HashMap::new(); // id → (taille, taille des morceaux)
    for name in ["rocketchat_uploads.files.bson", "fs.files.bson"] {
        if let Ok(mut rd) = Reader::open(&dir.join(name)).await {
            while let Some(d) = rd.next().await? {
                if let (Some(id), Some(len)) = (d.id("_id"), d.int("length")) {
                    grid.insert(id, (len, d.int("chunkSize").unwrap_or(261_120).max(1)));
                }
            }
        }
    }

    /* Messages */
    step("Lecture des messages");
    let (mut system, mut hidden, mut orphans) = (0, 0, 0);
    let mut msgs: Vec<Msg> = Vec::new();
    let mut rd = Reader::open(&dir.join("rocketchat_message.bson")).await?;
    while let Some(d) = rd.next().await? {
        // Anciennes versions d'un message modifié.
        if d.bool("_hidden") == Some(true) {
            hidden += 1;
            continue;
        }
        // Messages système (« X a rejoint le salon »…).
        if d.text("t").is_some() {
            system += 1;
            continue;
        }
        let (Some(rc_id), Some(room)) = (d.id("_id"), d.id("rid").and_then(|r| rooms.get(&r).copied())) else {
            orphans += 1;
            continue;
        };
        let author = d.doc("u");
        let user = author.and_then(|u| u.id("_id")).and_then(|u| users.get(&u).copied());
        let author_name = if user.is_none() { author.and_then(|u| u.text("username")).map(|n| truncate(n, 80)) } else { None };
        let mut body = d.str("msg").unwrap_or("").trim().to_string();
        let mut files: Vec<(String, String)> = Vec::new();
        for f in d.arr("files").iter().filter_map(Bson::as_doc) {
            if let Some(id) = f.id("_id") {
                add_file(&mut files, id, f.text("name").unwrap_or("fichier"));
            }
        }
        if let Some(f) = d.doc("file") {
            if let Some(id) = f.id("_id") {
                add_file(&mut files, id, f.text("name").unwrap_or("fichier"));
            }
        }
        for a in d.arr("attachments").iter().filter_map(Bson::as_doc) {
            let link = a.text("title_link").or_else(|| a.text("image_url")).unwrap_or("");
            if let Some(rest) = link.split("/file-upload/").nth(1) {
                if body.is_empty() {
                    body = a.text("description").unwrap_or("").to_string();
                }
                if files.is_empty() {
                    if let Some(id) = rest.split('/').next().filter(|s| !s.is_empty()) {
                        add_file(&mut files, id.to_string(), a.text("title").unwrap_or("fichier"));
                    }
                }
                continue;
            }
            // Citation d'un autre message : le lien est déjà dans le texte.
            if a.text("message_link").is_some() {
                continue;
            }
            // Contenu envoyé par une intégration : titre, texte et champs.
            let mut parts: Vec<String> = ["pretext", "title", "text"].iter().filter_map(|k| a.text(k)).map(String::from).collect();
            for f in a.arr("fields").iter().filter_map(Bson::as_doc) {
                if let (Some(t), Some(v)) = (f.text("title"), f.text("value")) {
                    parts.push(format!("{t} : {v}"));
                }
            }
            if !parts.is_empty() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(&parts.join("\n"));
            }
        }
        let mut reactions = Vec::new();
        if let Some(r) = d.doc("reactions") {
            for (code, v) in &r.0 {
                let names: Vec<String> = v
                    .as_doc()
                    .map(|v| v.arr("usernames").iter().filter_map(Bson::as_str).map(str::to_lowercase).collect())
                    .unwrap_or_default();
                if let Some(em) = emoji(code) {
                    reactions.push((em, names));
                }
            }
        }
        let ids_in = |key: &str| -> Vec<i64> {
            d.arr(key).iter().filter_map(Bson::as_doc).filter_map(|x| x.id("_id")).filter_map(|u| users.get(&u).copied()).collect()
        };
        let ts = d.date("ts").unwrap_or(now);
        msgs.push(Msg {
            rc_id,
            room,
            ts,
            user,
            author_name,
            body,
            tmid: d.text("tmid").map(String::from),
            edited: d.date("editedAt"),
            files,
            reactions,
            pinned: (d.bool("pinned") == Some(true)).then(|| {
                (d.date("pinnedAt").unwrap_or(ts), d.doc("pinnedBy").and_then(|p| p.id("_id")).and_then(|u| users.get(&u).copied()))
            }),
            starred: ids_in("starred"),
            mentions: ids_in("mentions"),
        });
        if msgs.len() % 20_000 == 0 {
            step(format!("Lecture des messages ({})", msgs.len()));
        }
    }

    // Contenu des fichiers utiles, morceau par morceau.
    let upload_dir = super::files::upload_dir(state);
    tokio::fs::create_dir_all(&upload_dir).await.map_err(e)?;
    let mut stored: HashMap<String, (String, i64)> = HashMap::new(); // id → (nom sur disque, octets écrits)
    for m in &msgs {
        for (id, _) in &m.files {
            if grid.contains_key(id) && !stored.contains_key(id) {
                let mut raw = [0u8; 16];
                rand::thread_rng().fill_bytes(&mut raw);
                stored.insert(id.clone(), (hex::encode(raw), 0));
            }
        }
    }
    for name in ["rocketchat_uploads.chunks.bson", "fs.chunks.bson"] {
        let Ok(mut rd) = Reader::open(&dir.join(name)).await else { continue };
        let mut n_chunks = 0u64;
        while let Some(c) = rd.next().await? {
            let Some(fid) = c.id("files_id") else { continue };
            let Some((disk, done)) = stored.get_mut(&fid) else { continue };
            let Some(Bson::Binary(data)) = c.get("data") else { continue };
            let chunk_size = grid[&fid].1;
            let path = upload_dir.join(&*disk);
            if *done == 0 {
                written.push(path.clone());
            }
            let mut f = tokio::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).await.map_err(e)?;
            f.seek(std::io::SeekFrom::Start((c.int("n").unwrap_or(0) * chunk_size) as u64)).await.map_err(e)?;
            f.write_all(data).await.map_err(e)?;
            *done += data.len() as i64;
            n_chunks += 1;
            if n_chunks % 2_000 == 0 {
                step(format!("Fichiers joints ({} Mo)", n_chunks * chunk_size as u64 / 1_048_576));
            }
        }
    }
    // Fichiers vides : rien dans les morceaux.
    for (id, (disk, done)) in &stored {
        if grid[id].0 == 0 && *done == 0 {
            let path = upload_dir.join(disk);
            tokio::fs::write(&path, b"").await.map_err(e)?;
            written.push(path);
        }
    }
    let complete = |id: &str| stored.get(id).is_some_and(|(_, done)| grid.get(id).is_some_and(|g| g.0 == *done));

    /* Écriture des messages */
    step("Écriture des messages");
    let mut missing_files = 0;
    for m in &mut msgs {
        for (id, name) in &m.files {
            if !complete(id) {
                missing_files += 1;
                if !m.body.is_empty() {
                    m.body.push('\n');
                }
                m.body.push_str(&format!("(fichier non récupéré : {name})"));
            }
        }
        if m.body.chars().count() > MAX_BODY_CHARS {
            m.body = truncate(&m.body, MAX_BODY_CHARS - 1) + "…";
        }
    }
    let before = msgs.len();
    msgs.retain(|m| !m.body.is_empty() || m.files.iter().any(|(id, _)| complete(id)));
    let empty = before - msgs.len();
    msgs.sort_by_key(|m| m.ts);
    let first: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) + 1 FROM messages").fetch_one(&mut **tx).await.map_err(e)?;
    let index: HashMap<&str, usize> = msgs.iter().enumerate().map(|(i, m)| (m.rc_id.as_str(), i)).collect();
    // Fil : la réponse pointe vers le message d'origine (même salon, plus ancien, lui-même hors fil).
    let parents: Vec<Option<i64>> = msgs
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let p = *index.get(m.tmid.as_deref()?)?;
            (p < i && msgs[p].room == m.room && msgs[p].tmid.is_none()).then_some(first + p as i64)
        })
        .collect();
    let rows: Vec<(i64, &Msg, Option<i64>)> = msgs.iter().enumerate().map(|(i, m)| (first + i as i64, m, parents[i])).collect();
    for (n, part) in rows.chunks(4_000).enumerate() {
        insert_rows!(
            tx,
            "INSERT INTO messages (id, room_id, user_id, parent_id, body, created_at, edited_at, pinned_at, pinned_by, bot_name)",
            10,
            part,
            |q, r| q
                .bind(r.0)
                .bind(r.1.room)
                .bind(r.1.user)
                .bind(r.2)
                .bind(&r.1.body)
                .bind(r.1.ts)
                .bind(r.1.edited)
                .bind(r.1.pinned.map(|p| p.0))
                .bind(r.1.pinned.and_then(|p| p.1))
                .bind(&r.1.author_name)
        );
        step(format!("Écriture des messages ({} / {})", (n * 4_000 + part.len()), rows.len()));
    }

    let mentions: Vec<(i64, i64)> = rows.iter().flat_map(|(id, m, _)| m.mentions.iter().map(move |u| (*id, *u))).collect();
    insert_rows!(tx, "INSERT IGNORE INTO mentions (message_id, user_id)", 2, mentions, |q, r| q.bind(r.0).bind(r.1));
    let saved: Vec<(i64, i64, i64)> = rows.iter().flat_map(|(id, m, _)| m.starred.iter().map(move |u| (*u, *id, m.ts))).collect();
    insert_rows!(tx, "INSERT IGNORE INTO saved_messages (user_id, message_id, created_at)", 3, saved, |q, r| q
        .bind(r.0)
        .bind(r.1)
        .bind(r.2));
    let mut reactions: Vec<(i64, i64, &str)> = Vec::new();
    for (id, m, _) in &rows {
        for (em, names) in &m.reactions {
            for u in names.iter().filter_map(|n| by_rc_name.get(n)) {
                reactions.push((*id, *u, em.as_str()));
            }
        }
    }
    insert_rows!(tx, "INSERT IGNORE INTO reactions (message_id, user_id, emoji)", 3, reactions, |q, r| q
        .bind(r.0)
        .bind(r.1)
        .bind(r.2));
    let mut attachments: Vec<(i64, i64, String, String, i64, String, i64)> = Vec::new();
    for (id, m, _) in &rows {
        for (fid, name) in &m.files {
            if !complete(fid) {
                continue;
            }
            let up = uploads.get(fid);
            let uploader = up.and_then(|u| u.user.as_ref()).and_then(|u| users.get(u).copied()).or(m.user).unwrap_or(admin_id);
            let mime = up.map(|u| u.mime.as_str()).filter(|t| t.contains('/') && t.len() <= 100).unwrap_or("application/octet-stream");
            let filename = truncate(up.map(|u| u.name.as_str()).unwrap_or(name), 200);
            attachments.push((*id, uploader, filename, mime.to_string(), grid[fid].0, stored[fid].0.clone(), up.and_then(|u| u.ts).unwrap_or(m.ts)));
        }
    }
    insert_rows!(
        tx,
        "INSERT INTO attachments (message_id, uploader_id, filename, mime, size, stored_name, created_at)",
        7,
        attachments,
        |q, r| q.bind(r.0).bind(r.1).bind(&r.2).bind(&r.3).bind(r.4).bind(&r.5).bind(r.6)
    );

    /* Position de lecture, fils suivis, emails */
    step("Position de lecture");
    // Par défaut tout est lu ; puis, pour chacun, jusqu'à sa dernière visite dans Rocket.Chat.
    sqlx::query(
        "UPDATE room_members rm SET last_read_id = (SELECT COALESCE(MAX(m.id), 0) FROM messages m WHERE m.room_id = rm.room_id),
         seen_id = (SELECT COALESCE(MAX(m.id), 0) FROM messages m WHERE m.room_id = rm.room_id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(e)?;
    for (room, user, ls) in &last_seen {
        sqlx::query(
            "UPDATE room_members SET last_read_id = (SELECT COALESCE(MAX(id), 0) FROM messages WHERE room_id = ? AND created_at <= ?),
             seen_id = (SELECT COALESCE(MAX(id), 0) FROM messages WHERE room_id = ? AND created_at <= ?)
             WHERE room_id = ? AND user_id = ?",
        )
        .bind(room)
        .bind(ls)
        .bind(room)
        .bind(ls)
        .bind(room)
        .bind(user)
        .execute(&mut **tx)
        .await
        .map_err(e)?;
    }
    // Fils : l'auteur du message d'origine et ceux qui ont répondu les suivent, déjà lus.
    sqlx::query(
        "INSERT IGNORE INTO thread_follows (message_id, user_id, last_read_id, following, created_at)
         SELECT r.parent_id, r.user_id, MAX(r.id), TRUE, ? FROM messages r
         WHERE r.parent_id IS NOT NULL AND r.user_id IS NOT NULL GROUP BY r.parent_id, r.user_id",
    )
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(e)?;
    sqlx::query(
        "INSERT IGNORE INTO thread_follows (message_id, user_id, last_read_id, following, created_at)
         SELECT m.id, m.user_id, (SELECT MAX(x.id) FROM messages x WHERE x.parent_id = m.id), TRUE, ? FROM messages m
         WHERE m.user_id IS NOT NULL AND EXISTS (SELECT 1 FROM messages x WHERE x.parent_id = m.id)",
    )
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(e)?;
    sqlx::query(
        "UPDATE thread_follows tf SET last_read_id = (SELECT MAX(x.id) FROM messages x WHERE x.parent_id = tf.message_id)
         WHERE EXISTS (SELECT 1 FROM messages x WHERE x.parent_id = tf.message_id)",
    )
    .execute(&mut **tx)
    .await
    .map_err(e)?;
    // Pas d'email « messages manqués » pour l'historique importé.
    sqlx::query("UPDATE users SET email_notified_id = (SELECT COALESCE(MAX(id), 0) FROM messages)")
        .execute(&mut **tx)
        .await
        .map_err(e)?;

    warnings.truncate(200);
    Ok(json!({
        "at": now_ms(),
        "users": { "created": created_users, "withPassword": with_password, "linked": linked },
        "rooms": { "created": created_rooms, "dms": dms, "merged": merged, "skipped": skipped_rooms, "members": members },
        "messages": { "imported": rows.len(), "system": system, "oldVersions": hidden, "orphans": orphans, "empty": empty,
                      "threads": parents.iter().filter(|p| p.is_some()).count(), "reactions": reactions.len() },
        "files": { "imported": attachments.len(), "missing": missing_files },
        "warnings": warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms() {
        assert_eq!(clean_username("jean.dupont"), "jean.dupont");
        assert_eq!(clean_username("éric"), "_ric");
        assert_eq!(clean_username("a"), "a_");
        assert_eq!(clean_room_name("Équipe Projet #1"), "équipe-projet--1");
        let mut taken = HashSet::from(["general".to_string()]);
        assert_eq!(unique("General", 40, &mut taken), "General-2");
        assert_eq!(emoji(":thumbsup:").as_deref(), Some("👍"));
        assert_eq!(emoji(":custom_emoji:").as_deref(), Some(":custom_emoji:"));
    }
}
