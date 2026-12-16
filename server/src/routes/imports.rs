//! Import depuis Mattermost et depuis Matrix (export d'un salon par Element).
//!
//! - **Mattermost** : l'archive `.zip` produite par `mmctl export create` (un fichier `.jsonl`,
//!   une ligne par objet, et un dossier `data/` avec les fichiers joints). Sont repris : comptes,
//!   canaux publics et privés avec leurs membres, messages directs et de groupe, messages, fils,
//!   réactions, épingles et fichiers joints. L'export ne contient pas les mots de passe. Comme
//!   pour Rocket.Chat, l'import se fait sur un Causerie sans aucun message.
//! - **Matrix** : l'export d'un salon fait par Element (« Exporter la discussion », format JSON),
//!   en `.zip` avec les pièces jointes ou en `.json` seul. Chaque import crée un canal privé ;
//!   il peut se faire sur un Causerie déjà utilisé. Element a déjà déchiffré les messages.
//!
//! Les deux sources sont d'abord lues vers un modèle commun (`Source`), puis écrites en une seule
//! transaction : en cas d'erreur, rien n'est importé.

use std::{
    collections::{HashMap, HashSet},
    io::BufRead,
    path::{Path as FsPath, PathBuf},
    sync::Mutex,
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use futures_util::StreamExt;
use rand::RngCore;
use serde_json::{json, Value};
use sqlx::{MySql, Transaction};
use tokio::io::{AsyncWriteExt, BufWriter};

use super::{
    backup::{finish, job_json, stamp, start_job, step},
    publish::MAX_BODY_CHARS,
    rcimport::{clean_room_name, clean_username, emoji, truncate, unique},
};
use crate::{
    archive::{self, Kind},
    auth::AdminUser,
    error::AppResult,
    fail,
    state::{now_ms, AppState},
};

type R<T> = Result<T, String>;

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// Comptes rendus des derniers imports : (Mattermost, Matrix).
static REPORTS: Mutex<(Option<Value>, Option<Value>)> = Mutex::new((None, None));

/* Modèle commun ------------------------------------------------------------------------ */

struct SrcUser {
    /// Identifiant dans la source (sert aux renvois : auteur, membre, réaction).
    key: String,
    username: String,
    display: String,
    email: Option<String>,
    admin: bool,
    disabled: bool,
    bot: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum RoomKind {
    Public,
    Private,
    Direct,
}

struct SrcRoom {
    key: String,
    kind: RoomKind,
    name: String,
    topic: String,
    /// (compte, rôle dans le salon)
    members: Vec<(String, &'static str)>,
}

struct SrcFile {
    /// Fichier extrait de l'archive ; `None` s'il n'y est pas.
    path: Option<PathBuf>,
    name: String,
}

struct SrcMsg {
    key: String,
    room: String,
    user: String,
    ts: i64,
    edited: Option<i64>,
    body: String,
    /// Message d'origine du fil.
    parent: Option<String>,
    /// (emoji, compte)
    reactions: Vec<(String, String)>,
    files: Vec<SrcFile>,
    pinned: bool,
}

#[derive(Default)]
struct Source {
    users: Vec<SrcUser>,
    rooms: Vec<SrcRoom>,
    msgs: Vec<SrcMsg>,
    warnings: Vec<String>,
    system: usize,
    old_versions: usize,
}

struct Options {
    /// Marque mise à la place du mot de passe des comptes créés (aucun mot de passe ne lui correspond).
    marker: &'static str,
    /// Import sur un Causerie neuf : les canaux de même nom sont fusionnés, tout est marqué lu.
    fresh: bool,
    /// Les emails de la source sont-ils tenus pour confirmés ?
    trust_email: bool,
    /// Compte ajouté comme propriétaire des canaux créés (celui qui importe).
    owner: Option<i64>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        _ => "application/octet-stream",
    }
}

/// Chemin relatif sans « .. » ni racine : rien ne doit sortir du dossier d'extraction.
fn safe(rel: &str) -> bool {
    !rel.is_empty() && !rel.contains('\\') && !rel.contains(':') && rel.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

/* Mattermost --------------------------------------------------------------------------- */

fn mm_post(src: &mut Source, base: &FsPath, key: String, room: &str, p: &Value, parent: Option<&str>) {
    let mut body = text(p, "message").trim().to_string();
    // Contenu envoyé par une intégration (webhook) : titre, texte et champs.
    for a in list(&p["props"], "attachments") {
        let mut parts: Vec<String> = ["pretext", "title", "text"].iter().map(|k| text(a, k)).filter(|t| !t.is_empty()).map(String::from).collect();
        for f in list(a, "fields") {
            if !text(f, "title").is_empty() && !text(f, "value").is_empty() {
                parts.push(format!("{} : {}", text(f, "title"), text(f, "value")));
            }
        }
        if !parts.is_empty() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(&parts.join("\n"));
        }
    }
    let ts = p["create_at"].as_i64().unwrap_or(0);
    let files = list(p, "attachments")
        .iter()
        .filter_map(|a| a["path"].as_str())
        .map(|rel| {
            let rel = rel.trim_start_matches("./").trim_start_matches('/');
            let found = if safe(rel) { [base.join("data").join(rel), base.join(rel)].into_iter().find(|p| p.is_file()) } else { None };
            SrcFile { path: found, name: rel.rsplit('/').next().unwrap_or("fichier").to_string() }
        })
        .collect();
    let reactions = list(p, "reactions")
        .iter()
        .filter_map(|r| Some((emoji(&format!(":{}:", r["emoji_name"].as_str()?))?, r["user"].as_str()?.to_lowercase())))
        .collect();
    src.msgs.push(SrcMsg {
        key,
        room: room.to_string(),
        user: text(p, "user").to_lowercase(),
        ts,
        edited: p["edit_at"].as_i64().filter(|e| *e > ts),
        body,
        parent: parent.map(String::from),
        reactions,
        files,
        pinned: p["is_pinned"].as_bool() == Some(true),
    });
}

fn dm_key(members: &Value) -> Option<(String, Vec<String>)> {
    let mut names: Vec<String> = members.as_array()?.iter().filter_map(Value::as_str).map(str::to_lowercase).collect();
    names.sort();
    names.dedup();
    (!names.is_empty()).then(|| (format!("dm:{}", names.join(",")), names))
}

fn parse_mattermost(root: &FsPath, files: &[String]) -> R<Source> {
    let jsonl = files
        .iter()
        .filter(|f| f.ends_with(".jsonl") && !f.rsplit('/').next().unwrap_or("").starts_with("._"))
        .min_by_key(|f| f.matches('/').count())
        .ok_or("Aucun fichier .jsonl dans cette archive : ce n'est pas un export Mattermost (mmctl export create)")?;
    let path = root.join(jsonl);
    let base = path.parent().unwrap_or(root).to_path_buf();
    let reader = std::io::BufReader::new(std::fs::File::open(&path).map_err(e)?);
    let mut src = Source::default();
    let mut rooms: HashMap<String, usize> = HashMap::new();
    let mut memberships: Vec<(String, String, &'static str)> = Vec::new();
    let (mut versioned, mut n) = (false, 0usize);
    for line in reader.lines() {
        let line = line.map_err(e)?;
        n += 1;
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&line).map_err(|err| format!("Ligne {n} illisible : {err}"))?;
        match text(&v, "type") {
            "version" => versioned = true,
            "channel" => {
                let c = &v["channel"];
                let key = format!("{}/{}", text(c, "team"), text(c, "name"));
                let name = if text(c, "display_name").is_empty() { text(c, "name") } else { text(c, "display_name") };
                let topic = if text(c, "header").is_empty() { text(c, "purpose") } else { text(c, "header") };
                rooms.insert(key.clone(), src.rooms.len());
                src.rooms.push(SrcRoom {
                    key,
                    kind: if text(c, "type") == "P" { RoomKind::Private } else { RoomKind::Public },
                    name: name.to_string(),
                    topic: topic.to_string(),
                    members: Vec::new(),
                });
            }
            kind @ ("user" | "bot") => {
                let u = &v[kind];
                let username = text(u, "username");
                if username.is_empty() {
                    continue;
                }
                let full = format!("{} {}", text(u, "first_name"), text(u, "last_name"));
                let display = [text(u, "nickname"), full.trim(), text(u, "display_name")].into_iter().find(|d| !d.is_empty()).unwrap_or(username);
                let key = username.to_lowercase();
                for team in list(u, "teams") {
                    for ch in list(team, "channels") {
                        let role = if text(ch, "roles").split_whitespace().any(|r| r == "channel_admin") { "owner" } else { "member" };
                        memberships.push((format!("{}/{}", text(team, "name"), text(ch, "name")), key.clone(), role));
                    }
                }
                src.users.push(SrcUser {
                    key,
                    username: username.to_string(),
                    display: display.to_string(),
                    email: Some(text(u, "email").to_lowercase()).filter(|m| m.contains('@')),
                    admin: kind == "user" && text(u, "roles").split_whitespace().any(|r| r == "system_admin"),
                    disabled: u["delete_at"].as_i64().unwrap_or(0) > 0,
                    bot: kind == "bot",
                });
            }
            "post" => {
                let p = &v["post"];
                if !text(p, "type").is_empty() {
                    // « X a rejoint le canal », changement d'en-tête…
                    src.system += 1;
                    continue;
                }
                let room = format!("{}/{}", text(p, "team"), text(p, "channel"));
                let key = format!("p{n}");
                mm_post(&mut src, &base, key.clone(), &room, p, None);
                for (i, r) in list(p, "replies").iter().enumerate() {
                    mm_post(&mut src, &base, format!("{key}r{i}"), &room, r, Some(&key));
                }
            }
            kind @ ("direct_channel" | "direct_post") => {
                let d = &v[kind];
                let Some((room, names)) = dm_key(if kind == "direct_post" { &d["channel_members"] } else { &d["members"] }) else { continue };
                if !rooms.contains_key(&room) {
                    rooms.insert(room.clone(), src.rooms.len());
                    src.rooms.push(SrcRoom {
                        key: room.clone(),
                        kind: RoomKind::Direct,
                        name: String::new(),
                        topic: String::new(),
                        members: names.into_iter().map(|n| (n, "member")).collect(),
                    });
                }
                if kind == "direct_post" {
                    if !text(d, "type").is_empty() {
                        src.system += 1;
                        continue;
                    }
                    let key = format!("d{n}");
                    mm_post(&mut src, &base, key.clone(), &room, d, None);
                    for (i, r) in list(d, "replies").iter().enumerate() {
                        mm_post(&mut src, &base, format!("{key}r{i}"), &room, r, Some(&key));
                    }
                }
            }
            // Équipes, emojis personnalisés, rôles… : sans équivalent repris.
            _ => {}
        }
        if n % 20_000 == 0 {
            step(format!("Lecture de l'export ({n} lignes)"));
        }
    }
    if !versioned || (src.users.is_empty() && src.msgs.is_empty()) {
        return Err("Ce fichier .jsonl n'est pas un export Mattermost (ligne « version », comptes et messages introuvables)".into());
    }
    for (room, user, role) in memberships {
        if let Some(&i) = rooms.get(&room) {
            src.rooms[i].members.push((user, role));
        }
    }
    Ok(src)
}

/* Matrix (export Element) -------------------------------------------------------------- */

/// « nom.ext » → (« nom », « .ext »), comme le fait Element pour nommer les fichiers exportés.
fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) => name.split_at(i),
        None => (name, ""),
    }
}

struct Media {
    path: PathBuf,
    dir: String,
    file: String,
    used: bool,
}

/// Element range chaque pièce jointe dans `images/`, `videos/`, `audio/`, `files/` ou `stickers/`,
/// sous le nom « <nom>-<date><ext> » : la date dépend de la langue d'Element, on s'en tient donc
/// au dossier, au début du nom et à l'extension, dans l'ordre des messages.
fn take_media(media: &mut [Media], dir: &str, names: &[&str], ext_override: Option<&str>) -> Option<PathBuf> {
    for name in names.iter().filter(|n| !n.is_empty()) {
        let (stem, ext) = split_name(name);
        let (stem, ext) = (format!("{}-", stem.to_lowercase()), ext_override.unwrap_or(ext).to_lowercase());
        let fits = |m: &Media| !m.used && m.file.starts_with(&stem) && m.file.ends_with(&ext);
        let found = media.iter().position(|m| m.dir == dir && fits(m)).or_else(|| media.iter().position(|m| fits(m)));
        if let Some(i) = found {
            media[i].used = true;
            return Some(media[i].path.clone());
        }
    }
    None
}

fn local_part(user_id: &str) -> &str {
    user_id.trim_start_matches('@').split(':').next().unwrap_or(user_id)
}

/// Réponse Matrix : le texte commence par la citation du message d'origine (« > <@qui:serveur> … »).
fn reply_body(body: &str, in_thread: bool, name: &dyn Fn(&str) -> String) -> String {
    let lines: Vec<&str> = body.lines().collect();
    let quoted = lines.iter().take_while(|l| l.starts_with("> ") || **l == ">").count();
    if quoted == 0 {
        return body.to_string();
    }
    let rest = lines[quoted..].iter().skip_while(|l| l.is_empty()).copied().collect::<Vec<_>>().join("\n");
    if in_thread {
        // Dans un fil, la citation ne fait que répéter le message précédent.
        return rest;
    }
    let mut quote: Vec<String> = lines[..quoted].iter().map(|l| l.to_string()).collect();
    let renamed = quote[0].strip_prefix("> <").and_then(|r| r.split_once("> ")).map(|(who, said)| format!("> **{}** : {said}", name(who)));
    if let Some(first) = renamed {
        quote[0] = first;
    }
    format!("{}\n\n{rest}", quote.join("\n"))
}

fn parse_matrix(json_path: &FsPath, root: &FsPath, files: &[String]) -> R<Source> {
    let raw = std::fs::read(json_path).map_err(e)?;
    let doc: Value = serde_json::from_slice(&raw).map_err(|err| format!("Fichier JSON illisible : {err}"))?;
    drop(raw);
    let events = doc["messages"]
        .as_array()
        .ok_or("Ce fichier n'est pas un export Element au format JSON (liste « messages » absente)")?;
    // Pièces jointes : les fichiers des sous-dossiers voisins de export.json.
    let base = json_path.parent().unwrap_or(root);
    let mut media: Vec<Media> = files
        .iter()
        .filter_map(|f| {
            let path = root.join(f);
            let rel = path.strip_prefix(base).ok()?.to_str()?.replace('\\', "/");
            let (dir, file) = rel.split_once('/')?;
            (!matches!(dir, "css" | "js") && !file.contains('/')).then(|| Media { path: path.clone(), dir: dir.to_string(), file: file.to_lowercase(), used: false })
        })
        .collect();
    media.sort_by(|a, b| a.file.cmp(&b.file));

    // Première passe : noms affichés, modifications, suppressions, réactions.
    let mut names: HashMap<String, String> = HashMap::new();
    let mut joined: Vec<String> = Vec::new();
    let mut edits: HashMap<String, (String, i64)> = HashMap::new();
    let mut redacted: HashSet<String> = HashSet::new();
    let mut reactions: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for ev in events {
        let (content, ts) = (&ev["content"], ev["origin_server_ts"].as_i64().unwrap_or(0));
        let rel = &content["m.relates_to"];
        match text(ev, "type") {
            "m.room.member" => {
                let who = text(ev, "state_key");
                if !text(content, "displayname").is_empty() {
                    names.insert(who.to_string(), text(content, "displayname").to_string());
                }
                if text(content, "membership") == "join" && !who.is_empty() {
                    joined.push(who.to_string());
                }
            }
            "m.room.redaction" => {
                redacted.insert(text(ev, "redacts").to_string());
                redacted.insert(text(content, "redacts").to_string());
            }
            "m.reaction" if text(rel, "rel_type") == "m.annotation" => {
                if let Some(em) = emoji(text(rel, "key")) {
                    reactions.entry(text(rel, "event_id").to_string()).or_default().push((em, text(ev, "sender").to_string()));
                }
            }
            "m.room.message" if text(rel, "rel_type") == "m.replace" => {
                let new = text(&content["m.new_content"], "body");
                let known = edits.get(text(rel, "event_id")).map(|(_, at)| *at).unwrap_or(0);
                if !new.is_empty() && ts >= known {
                    edits.insert(text(rel, "event_id").to_string(), (new.to_string(), ts));
                }
            }
            _ => {}
        }
    }
    let name_of = |id: &str| names.get(id).cloned().unwrap_or_else(|| local_part(id).to_string());

    let mut src = Source::default();
    let mut senders: HashSet<String> = HashSet::new();
    for ev in events {
        let kind = text(ev, "type");
        if !matches!(kind, "m.room.message" | "m.sticker") {
            if !matches!(kind, "m.reaction" | "m.room.redaction") {
                src.system += 1;
            }
            continue;
        }
        let (content, id, sender) = (&ev["content"], text(ev, "event_id"), text(ev, "sender"));
        let rel = &content["m.relates_to"];
        if text(rel, "rel_type") == "m.replace" {
            src.old_versions += 1;
            continue;
        }
        // Message supprimé : il ne reste que l'enveloppe.
        let hollow = content.as_object().is_none_or(|c| c.is_empty());
        if redacted.contains(id) || !ev["unsigned"]["redacted_because"].is_null() || hollow || sender.is_empty() {
            continue;
        }
        let ts = ev["origin_server_ts"].as_i64().unwrap_or(0);
        let in_thread = text(rel, "rel_type") == "m.thread";
        let edit = edits.get(id);
        let mut body = edit.map(|(b, _)| b.as_str()).unwrap_or(text(content, "body")).to_string();
        if !rel["m.in_reply_to"].is_null() {
            body = reply_body(&body, in_thread, &name_of);
        }
        let msgtype = if kind == "m.sticker" { "m.sticker" } else { text(content, "msgtype") };
        let mut msg_files = Vec::new();
        match msgtype {
            "m.emote" => body = format!("_{} {body}_", name_of(sender)),
            "m.image" | "m.video" | "m.audio" | "m.file" | "m.sticker" => {
                let dir = match msgtype {
                    "m.image" => "images",
                    "m.video" => "videos",
                    "m.audio" => "audio",
                    "m.sticker" => "stickers",
                    _ => "files",
                };
                let original = text(content, "body");
                let filename = if text(content, "filename").is_empty() { original } else { text(content, "filename") };
                let path = take_media(&mut media, dir, &[original, filename], (msgtype == "m.sticker").then_some(".png"));
                // Le texte n'est une légende que s'il diffère du nom du fichier.
                if body == filename || msgtype == "m.sticker" {
                    body.clear();
                }
                let name = if msgtype == "m.sticker" { format!("{}.png", split_name(filename).0) } else { filename.to_string() };
                msg_files.push(SrcFile { path, name: if name.is_empty() { "fichier".into() } else { name } });
            }
            _ => {}
        }
        senders.insert(sender.to_string());
        src.msgs.push(SrcMsg {
            key: id.to_string(),
            room: "salon".into(),
            user: sender.to_string(),
            ts,
            edited: edit.map(|(_, at)| *at),
            body: body.trim().to_string(),
            parent: in_thread.then(|| text(rel, "event_id").to_string()),
            reactions: reactions.remove(id).unwrap_or_default(),
            files: msg_files,
            pinned: false,
        });
    }
    if src.msgs.is_empty() {
        return Err("Aucun message dans cet export".into());
    }
    let mut people: Vec<String> = senders.into_iter().chain(joined).collect();
    people.extend(src.msgs.iter().flat_map(|m| m.reactions.iter().map(|(_, who)| who.clone())));
    people.sort();
    people.dedup();
    src.users = people
        .iter()
        .map(|id| SrcUser { key: id.clone(), username: local_part(id).to_string(), display: name_of(id), email: None, admin: false, disabled: false, bot: false })
        .collect();
    let room_name = if text(&doc, "room_name").is_empty() { "salon-matrix" } else { text(&doc, "room_name") };
    src.rooms.push(SrcRoom {
        key: "salon".into(),
        kind: RoomKind::Private,
        name: room_name.to_string(),
        topic: text(&doc, "topic").to_string(),
        members: people.into_iter().map(|p| (p, "member")).collect(),
    });
    Ok(src)
}

/* Écriture ----------------------------------------------------------------------------- */

struct Ready {
    key: String,
    room: i64,
    user: Option<i64>,
    author: Option<String>,
    ts: i64,
    edited: Option<i64>,
    body: String,
    parent: Option<String>,
    pinned: bool,
    reactions: Vec<(String, i64)>,
    /// (nom sur disque, nom d'origine, octets)
    files: Vec<(String, String, i64)>,
}

fn id_list(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

async fn write(state: &AppState, tx: &mut Transaction<'static, MySql>, written: &mut Vec<PathBuf>, mut src: Source, opt: &Options) -> R<Value> {
    let now = now_ms();
    let mut warnings = std::mem::take(&mut src.warnings);
    if opt.fresh {
        // Revérifié dans la transaction : rien n'a été écrit entre-temps.
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages").fetch_one(&mut **tx).await.map_err(e)?;
        if n > 0 {
            return Err("Causerie contient déjà des messages".into());
        }
    }

    /* Comptes */
    step("Comptes");
    let existing: Vec<(i64, String, Option<String>)> = sqlx::query_as("SELECT id, username, email FROM users").fetch_all(&mut **tx).await.map_err(e)?;
    let mut taken_names: HashSet<String> = existing.iter().map(|u| u.1.to_lowercase()).collect();
    let mut taken_emails: HashSet<String> = existing.iter().filter_map(|u| u.2.as_ref().map(|m| m.to_lowercase())).collect();
    let by_name: HashMap<String, i64> = existing.iter().map(|u| (u.1.to_lowercase(), u.0)).collect();
    let mut users: HashMap<String, i64> = HashMap::new();
    let (mut created_users, mut linked) = (0, Vec::new());
    for u in &src.users {
        if let Some(&id) = by_name.get(&u.username.to_lowercase()) {
            users.insert(u.key.clone(), id);
            linked.push(u.username.clone());
            continue;
        }
        let name = unique(&clean_username(&u.username), 32, &mut taken_names);
        if name != u.username {
            warnings.push(format!("Compte « {} » renommé « {name} »", u.username));
        }
        let email = u.email.clone().filter(|m| m.len() <= 255 && !taken_emails.contains(m));
        if let Some(m) = &email {
            taken_emails.insert(m.clone());
        }
        let id = sqlx::query(
            "INSERT INTO users (username, display_name, password_hash, role, disabled, created_at, email, email_verified, bot)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&name)
        .bind(truncate(&u.display, 64))
        .bind(if u.bot { "!bot" } else { opt.marker })
        .bind(if u.admin && !u.bot { "admin" } else { "user" })
        .bind(u.disabled)
        .bind(now)
        .bind(&email)
        .bind(email.is_some() && opt.trust_email)
        .bind(u.bot)
        .execute(&mut **tx)
        .await
        .map_err(e)?
        .last_insert_id() as i64;
        users.insert(u.key.clone(), id);
        created_users += 1;
    }

    /* Salons et membres */
    step("Salons");
    let pre_rooms: HashMap<String, i64> = sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM rooms WHERE name IS NOT NULL")
        .fetch_all(&mut **tx)
        .await
        .map_err(e)?
        .into_iter()
        .map(|(id, name)| (name.to_lowercase(), id))
        .collect();
    let mut taken_rooms: HashSet<String> = pre_rooms.keys().cloned().collect();
    let mut first_ts: HashMap<String, i64> = HashMap::new();
    for m in &src.msgs {
        let t = first_ts.entry(m.room.clone()).or_insert(m.ts);
        *t = (*t).min(m.ts);
    }
    let mut rooms: HashMap<String, i64> = HashMap::new();
    let mut room_ids: Vec<i64> = Vec::new();
    let (mut created_rooms, mut dms, mut merged, mut skipped_rooms, mut members) = (0, 0, 0, 0, 0);
    for r in &src.rooms {
        let ts = first_ts.get(&r.key).copied().filter(|t| *t > 0).unwrap_or(now);
        let mut people: Vec<(i64, &str)> = r.members.iter().filter_map(|(k, role)| users.get(k).map(|id| (*id, *role))).collect();
        let id = if r.kind == RoomKind::Direct {
            let mut ids: Vec<i64> = people.iter().map(|p| p.0).collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                skipped_rooms += 1;
                continue;
            }
            let key = if ids.len() == 1 { format!("{0}:{0}", ids[0]) } else { ids.iter().map(i64::to_string).collect::<Vec<_>>().join(":") };
            dms += 1;
            if ids.len() > 10 || key.len() > 48 {
                // Trop de participants pour un message direct de Causerie : groupe privé.
                let name = unique("conversation", 40, &mut taken_rooms);
                warnings.push(format!("Message de groupe à {} personnes importé comme groupe privé « {name} »", ids.len()));
                sqlx::query("INSERT INTO rooms (type, name, created_by, created_at) VALUES ('private', ?, ?, ?)")
                    .bind(&name)
                    .bind(opt.owner)
                    .bind(ts)
                    .execute(&mut **tx)
                    .await
                    .map_err(e)?
                    .last_insert_id() as i64
            } else {
                let found: Option<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE dm_key = ?").bind(&key).fetch_optional(&mut **tx).await.map_err(e)?;
                match found {
                    Some(id) => id,
                    None => sqlx::query("INSERT INTO rooms (type, dm_key, created_at) VALUES ('dm', ?, ?)")
                        .bind(&key)
                        .bind(ts)
                        .execute(&mut **tx)
                        .await
                        .map_err(e)?
                        .last_insert_id() as i64,
                }
            }
        } else {
            let base = clean_room_name(&r.name);
            match pre_rooms.get(&base) {
                Some(&id) if opt.fresh => {
                    merged += 1;
                    id
                }
                _ => {
                    let name = unique(&base, 40, &mut taken_rooms);
                    if name != base {
                        warnings.push(format!("Salon « {} » nommé « {name} » (le nom était pris)", r.name));
                    }
                    created_rooms += 1;
                    if let Some(owner) = opt.owner {
                        people.retain(|p| p.0 != owner);
                        people.push((owner, "owner"));
                    }
                    sqlx::query("INSERT INTO rooms (type, name, topic, created_by, created_at) VALUES (?, ?, ?, ?, ?)")
                        .bind(if r.kind == RoomKind::Public { "public" } else { "private" })
                        .bind(&name)
                        .bind(truncate(&r.topic, 250))
                        .bind(opt.owner)
                        .bind(ts)
                        .execute(&mut **tx)
                        .await
                        .map_err(e)?
                        .last_insert_id() as i64
                }
            }
        };
        for (uid, role) in &people {
            sqlx::query(
                "INSERT INTO room_members (room_id, user_id, role, joined_at) VALUES (?, ?, ?, ?)
                 ON DUPLICATE KEY UPDATE role = IF(role = 'member', VALUES(role), role)",
            )
            .bind(id)
            .bind(uid)
            .bind(role)
            .bind(ts)
            .execute(&mut **tx)
            .await
            .map_err(e)?;
            members += 1;
        }
        rooms.insert(r.key.clone(), id);
        room_ids.push(id);
    }
    room_ids.sort_unstable();
    room_ids.dedup();

    /* Fichiers joints : déplacés dans le dossier des envois */
    step("Fichiers joints");
    let upload_dir = super::files::upload_dir(state);
    tokio::fs::create_dir_all(&upload_dir).await.map_err(e)?;
    let (mut orphans, mut missing_files, mut empty, mut moved) = (0, 0, 0, 0u64);
    let mut ready: Vec<Ready> = Vec::with_capacity(src.msgs.len());
    for m in std::mem::take(&mut src.msgs) {
        let Some(&room) = rooms.get(&m.room) else {
            orphans += 1;
            continue;
        };
        let mut body = m.body;
        let mut files = Vec::new();
        for f in m.files {
            let size = match &f.path {
                Some(p) => tokio::fs::metadata(p).await.ok().filter(|md| md.is_file()).map(|md| md.len() as i64),
                None => None,
            };
            let (Some(path), Some(size)) = (f.path, size) else {
                missing_files += 1;
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(&format!("(fichier non récupéré : {})", f.name));
                continue;
            };
            let mut raw = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut raw);
            let disk = hex::encode(raw);
            let dest = upload_dir.join(&disk);
            if tokio::fs::rename(&path, &dest).await.is_err() {
                // Autre disque : copie.
                tokio::fs::copy(&path, &dest).await.map_err(e)?;
            }
            written.push(dest);
            moved += size as u64;
            files.push((disk, truncate(&f.name, 200), size));
            if written.len() % 500 == 0 {
                step(format!("Fichiers joints ({} Mo)", moved / 1_048_576));
            }
        }
        if body.chars().count() > MAX_BODY_CHARS {
            body = truncate(&body, MAX_BODY_CHARS - 1) + "…";
        }
        if body.is_empty() && files.is_empty() {
            empty += 1;
            continue;
        }
        let user = users.get(&m.user).copied();
        ready.push(Ready {
            key: m.key,
            room,
            user,
            author: if user.is_none() { Some(truncate(&m.user, 80)).filter(|a| !a.is_empty()) } else { None },
            ts: m.ts,
            edited: m.edited,
            body,
            parent: m.parent,
            pinned: m.pinned,
            reactions: m.reactions.into_iter().filter_map(|(em, who)| users.get(&who).map(|id| (em, *id))).collect(),
            files,
        });
    }

    /* Messages : dans l'ordre des dates ; la base donne les numéros, par lots qui se suivent */
    step("Écriture des messages");
    ready.sort_by_key(|m| m.ts);
    let index: HashMap<&str, usize> = ready.iter().enumerate().map(|(i, m)| (m.key.as_str(), i)).collect();
    // Fil : la réponse pointe vers le message d'origine (même salon, plus ancien, lui-même hors fil).
    let parents: Vec<Option<usize>> = ready
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let p = *index.get(m.parent.as_deref()?)?;
            (p < i && ready[p].room == m.room && ready[p].parent.is_none()).then_some(p)
        })
        .collect();
    let mut ids: Vec<i64> = vec![0; ready.len()];
    let mut start = 0;
    while start < ready.len() {
        // Un lot s'arrête avant une réponse dont le message d'origine est dans ce même lot.
        let mut end = start + 1;
        while end < ready.len() && end - start < 400 && parents[end].is_none_or(|p| p < start) {
            end += 1;
        }
        let sql = format!(
            "INSERT INTO messages (room_id, user_id, parent_id, body, created_at, edited_at, pinned_at, bot_name) VALUES {}",
            vec!["(?,?,?,?,?,?,?,?)"; end - start].join(",")
        );
        let mut q = sqlx::query(&sql);
        for i in start..end {
            let m = &ready[i];
            q = q
                .bind(m.room)
                .bind(m.user)
                .bind(parents[i].map(|p| ids[p]))
                .bind(&m.body)
                .bind(m.ts)
                .bind(m.edited)
                .bind(m.pinned.then_some(m.ts))
                .bind(&m.author);
        }
        let first = q.execute(&mut **tx).await.map_err(e)?.last_insert_id() as i64;
        for i in start..end {
            ids[i] = first + (i - start) as i64;
        }
        if end / 4_000 != start / 4_000 {
            step(format!("Écriture des messages ({end} / {})", ready.len()));
        }
        start = end;
    }
    // Garde-fou : les numéros attribués sont bien ceux des messages écrits.
    if let (Some(&lo), Some(&hi)) = (ids.first(), ids.last()) {
        let sql = format!("SELECT COUNT(*) FROM messages WHERE id BETWEEN ? AND ? AND room_id IN ({})", id_list(&room_ids));
        let n: i64 = sqlx::query_scalar(&sql).bind(lo).bind(hi).fetch_one(&mut **tx).await.map_err(e)?;
        if n < ready.len() as i64 {
            return Err("La base n'a pas numéroté les messages à la suite : import annulé".into());
        }
    }

    let fallback_uploader = opt.owner.or_else(|| existing.first().map(|u| u.0)).unwrap_or(0);
    let mut reactions: Vec<(i64, i64, &str)> = Vec::new();
    let mut attachments: Vec<(i64, i64, &str, &str, i64, &str, i64)> = Vec::new();
    for (i, m) in ready.iter().enumerate() {
        reactions.extend(m.reactions.iter().map(|(em, who)| (ids[i], *who, em.as_str())));
        let uploader = m.user.unwrap_or(fallback_uploader);
        attachments.extend(m.files.iter().map(|(disk, name, size)| (ids[i], uploader, name.as_str(), mime_of(name), *size, disk.as_str(), m.ts)));
    }
    for chunk in reactions.chunks(400) {
        let sql = format!("INSERT IGNORE INTO reactions (message_id, user_id, emoji) VALUES {}", vec!["(?,?,?)"; chunk.len()].join(","));
        let mut q = sqlx::query(&sql);
        for r in chunk {
            q = q.bind(r.0).bind(r.1).bind(r.2);
        }
        q.execute(&mut **tx).await.map_err(e)?;
    }
    for chunk in attachments.chunks(400) {
        let sql = format!(
            "INSERT INTO attachments (message_id, uploader_id, filename, mime, size, stored_name, created_at) VALUES {}",
            vec!["(?,?,?,?,?,?,?)"; chunk.len()].join(",")
        );
        let mut q = sqlx::query(&sql);
        for r in chunk {
            q = q.bind(r.0).bind(r.1).bind(r.2).bind(r.3).bind(r.4).bind(r.5).bind(r.6);
        }
        q.execute(&mut **tx).await.map_err(e)?;
    }

    /* Position de lecture et fils suivis, pour les seuls salons importés */
    step("Position de lecture");
    for chunk in room_ids.chunks(500) {
        let list = id_list(chunk);
        // L'historique importé est déjà lu.
        sqlx::query(&format!(
            "UPDATE room_members rm SET last_read_id = (SELECT COALESCE(MAX(m.id), 0) FROM messages m WHERE m.room_id = rm.room_id),
             seen_id = (SELECT COALESCE(MAX(m.id), 0) FROM messages m WHERE m.room_id = rm.room_id) WHERE rm.room_id IN ({list})"
        ))
        .execute(&mut **tx)
        .await
        .map_err(e)?;
        // Fils : ceux qui ont répondu et l'auteur du message d'origine les suivent, déjà lus.
        sqlx::query(&format!(
            "INSERT IGNORE INTO thread_follows (message_id, user_id, last_read_id, following, created_at)
             SELECT r.parent_id, r.user_id, MAX(r.id), TRUE, ? FROM messages r
             WHERE r.parent_id IS NOT NULL AND r.user_id IS NOT NULL AND r.room_id IN ({list}) GROUP BY r.parent_id, r.user_id"
        ))
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(e)?;
        sqlx::query(&format!(
            "INSERT IGNORE INTO thread_follows (message_id, user_id, last_read_id, following, created_at)
             SELECT m.id, m.user_id, (SELECT MAX(x.id) FROM messages x WHERE x.parent_id = m.id), TRUE, ? FROM messages m
             WHERE m.user_id IS NOT NULL AND m.room_id IN ({list}) AND EXISTS (SELECT 1 FROM messages x WHERE x.parent_id = m.id)"
        ))
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(e)?;
        sqlx::query(&format!(
            "UPDATE thread_follows tf JOIN messages p ON p.id = tf.message_id
             SET tf.last_read_id = (SELECT MAX(x.id) FROM messages x WHERE x.parent_id = tf.message_id)
             WHERE p.room_id IN ({list}) AND EXISTS (SELECT 1 FROM messages x WHERE x.parent_id = tf.message_id)"
        ))
        .execute(&mut **tx)
        .await
        .map_err(e)?;
    }
    if opt.fresh {
        // Pas d'email « messages manqués » pour l'historique importé.
        sqlx::query("UPDATE users SET email_notified_id = (SELECT COALESCE(MAX(id), 0) FROM messages)").execute(&mut **tx).await.map_err(e)?;
    }

    warnings.truncate(200);
    Ok(json!({
        "at": now_ms(),
        "users": { "created": created_users, "withPassword": 0, "linked": linked },
        "rooms": { "created": created_rooms, "dms": dms, "merged": merged, "skipped": skipped_rooms, "members": members },
        "messages": { "imported": ready.len(), "system": src.system, "oldVersions": src.old_versions, "orphans": orphans, "empty": empty,
                      "threads": parents.iter().filter(|p| p.is_some()).count(), "reactions": reactions.len() },
        "files": { "imported": attachments.len(), "missing": missing_files },
        "warnings": warnings,
    }))
}

/* Routes ------------------------------------------------------------------------------- */

fn import_dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("import")
}

async fn has_messages(state: &AppState) -> AppResult<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages").fetch_one(&state.db).await?;
    Ok(n > 0)
}

/// GET /api/admin/import/autres : tâche en cours et derniers comptes rendus.
pub async fn status(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let (mattermost, matrix) = REPORTS.lock().unwrap().clone();
    Ok(Json(json!({ "job": job_json(), "empty": !has_messages(&state).await?, "reports": { "mattermost": mattermost, "matrix": matrix } })))
}

/// Lit le fichier reçu (extraction comprise) : travail sur disque, hors des tâches asynchrones.
fn read_source(source: &str, file: &FsPath, tmp: &FsPath) -> R<Source> {
    if matches!(archive::kind_of(file)?, Kind::Json) {
        return match source {
            "matrix" => parse_matrix(file, tmp, &[]),
            _ => Err("Mattermost : déposez l'archive .zip produite par « mmctl export create », pas un fichier seul".into()),
        };
    }
    step("Extraction de l'archive");
    let files = archive::extract(file, tmp, &|name| !name.starts_with("__MACOSX/"), &|bytes| step(format!("Extraction de l'archive ({} Mo)", bytes / 1_048_576)))?;
    step("Lecture de l'export");
    match source {
        "matrix" => {
            let json = files
                .iter()
                .filter(|f| f.ends_with(".json") && !f.rsplit('/').next().unwrap_or("").starts_with("._"))
                .min_by_key(|f| (!f.ends_with("export.json"), f.matches('/').count()))
                .ok_or("Aucun fichier export.json dans cette archive : dans Element, exportez la discussion au format JSON")?;
            parse_matrix(&tmp.join(json), tmp, &files)
        }
        _ => parse_mattermost(tmp, &files),
    }
}

async fn run(state: &AppState, source: &'static str, file: PathBuf, tmp: PathBuf, admin_id: i64) -> R<Value> {
    let src = tokio::task::spawn_blocking(move || read_source(source, &file, &tmp)).await.map_err(e)??;
    tracing::info!("import {source} : {} comptes, {} salons, {} messages lus dans l'export", src.users.len(), src.rooms.len(), src.msgs.len());
    let opt = match source {
        "matrix" => Options { marker: "*matrix", fresh: false, trust_email: false, owner: Some(admin_id) },
        _ => Options { marker: "*mattermost", fresh: true, trust_email: true, owner: None },
    };
    let mut written: Vec<PathBuf> = Vec::new();
    let mut tx = state.db.begin().await.map_err(e)?;
    match write(state, &mut tx, &mut written, src, &opt).await {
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

/// POST /api/admin/import/{mattermost|matrix} : le fichier est le corps de la requête.
pub async fn upload(State(state): State<AppState>, admin: AdminUser, Path(source): Path<String>, body: Body) -> AppResult<Response> {
    let source: &'static str = match source.as_str() {
        "mattermost" => "mattermost",
        "matrix" => "matrix",
        _ => fail!(not_found, "Source d'import inconnue"),
    };
    if source == "mattermost" && has_messages(&state).await? {
        fail!(conflict, "Causerie contient déjà des messages : l'import de Mattermost se fait seulement sur un Causerie neuf");
    }
    start_job("import")?;
    step("Réception du fichier");
    let dir = import_dir(&state);
    let path = dir.join(format!("{source}-{}.bin", stamp(now_ms())));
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

    let (admin_id, admin_name) = (admin.0.id, admin.0.username.clone());
    tokio::spawn(async move {
        let tmp = import_dir(&state).join(format!("extraction-{source}"));
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        let result = run(&state, source, path.clone(), tmp.clone(), admin_id).await;
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        let _ = tokio::fs::remove_file(&path).await;
        match result {
            Ok(report) => {
                let summary = format!(
                    "Import terminé : {} comptes, {} salons, {} messages, {} fichiers",
                    report["users"]["created"], report["rooms"]["created"], report["messages"]["imported"], report["files"]["imported"]
                );
                tracing::info!(
                    "import {source} lancé par {admin_name} : {summary} ({} fichiers non récupérés, {} remarques)",
                    report["files"]["missing"],
                    report["warnings"].as_array().map_or(0, Vec::len)
                );
                let detail = json!({ "messages": report["messages"]["imported"], "users": report["users"]["created"] });
                super::audit::log(&state, admin_id, "data.import", source, detail).await;
                {
                    let mut reports = REPORTS.lock().unwrap();
                    if source == "matrix" {
                        reports.1 = Some(report);
                    } else {
                        reports.0 = Some(report);
                    }
                }
                // Les fenêtres ouvertes se rechargent pour afficher les données importées.
                state.hub.broadcast(&json!({ "type": "server.restored" })).await;
                finish(Ok(summary));
            }
            Err(err) => {
                tracing::warn!("import {source} lancé par {admin_name} : échec, rien n'a été importé : {err}");
                finish(Err(err));
            }
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_textes() {
        let name = |id: &str| if id == "@alice:ex.org" { "Alice".to_string() } else { id.to_string() };
        assert_eq!(reply_body("> <@alice:ex.org> bonjour\n\nsalut", false, &name), "> **Alice** : bonjour\n\nsalut");
        assert_eq!(reply_body("> <@alice:ex.org> bonjour\n> suite\n\nsalut", true, &name), "salut");
        assert_eq!(reply_body("sans citation", false, &name), "sans citation");
        assert_eq!(local_part("@jean.dupont:matrix.org"), "jean.dupont");
        assert_eq!(split_name("photo.de.groupe.JPG"), ("photo.de.groupe", ".JPG"));
    }

    #[test]
    fn matrix_pieces_jointes() {
        let m = |dir: &str, file: &str| Media { path: PathBuf::from(format!("{dir}/{file}")), dir: dir.into(), file: file.into(), used: false };
        let mut media = vec![m("images", "photo-12-16-2026 at 2-30-00 pm.png"), m("images", "photo-12-17-2026 at 9-00-00 am.png"), m("files", "devis-16-12-2026.pdf")];
        assert_eq!(take_media(&mut media, "images", &["Photo.png"], None), Some(PathBuf::from("images/photo-12-16-2026 at 2-30-00 pm.png")));
        assert_eq!(take_media(&mut media, "images", &["photo.png"], None), Some(PathBuf::from("images/photo-12-17-2026 at 9-00-00 am.png")));
        assert_eq!(take_media(&mut media, "images", &["photo.png"], None), None);
        assert_eq!(take_media(&mut media, "files", &["une légende", "devis.pdf"], None), Some(PathBuf::from("files/devis-16-12-2026.pdf")));
        assert!(safe("data/a/b.png") && !safe("../x") && !safe("/etc/passwd") && !safe("a//b"));
    }
}
