//! Personnalisation de l'instance par l'administrateur : nom, couleurs, police, logo,
//! icône d'onglet, page de connexion et écran d'accueil (quand aucune conversation n'est ouverte).
//!
//! Les réglages tiennent dans un document JSON (table `site_settings`, ligne `branding`).
//! Les fichiers (images, police) sont rangés dans `données/branding/` sous un nom aléatoire qui
//! change à chaque envoi : ils sont servis sans session (page de connexion) et mis en cache longtemps.

use std::path::PathBuf;

use axum::{
    body::Bytes,
    extract::{Multipart, Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{parse, trimmed};
use crate::{
    auth::{AdminUser, AuthUser},
    error::{AppError, AppResult},
    fail,
    state::AppState,
};

/// Emplacements de fichiers : (nom, taille maximale, polices acceptées ?).
const SLOTS: [(&str, usize, bool); 4] = [
    ("logo", 2 * 1024 * 1024, false),
    ("favicon", 512 * 1024, false),
    ("background", 5 * 1024 * 1024, false),
    ("font", 3 * 1024 * 1024, true),
];

const FONTS: [&str; 6] = ["system", "humanist", "geometric", "rounded", "serif", "custom"];

fn dir(state: &AppState) -> PathBuf {
    state.config.data_dir.join("branding")
}

/// Type d'un fichier d'après ses premiers octets, avec son extension.
pub(crate) fn sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    let head = std::str::from_utf8(&bytes[..bytes.len().min(512)]).unwrap_or("").trim_start_matches('\u{feff}').trim_start();
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => ("image/png", "png"),
        [0xFF, 0xD8, 0xFF, ..] => ("image/jpeg", "jpg"),
        [b'G', b'I', b'F', b'8', ..] => ("image/gif", "gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ("image/webp", "webp"),
        [0, 0, 1, 0, ..] => ("image/x-icon", "ico"),
        [b'w', b'O', b'F', b'2', ..] => ("font/woff2", "woff2"),
        [b'w', b'O', b'F', b'F', ..] => ("font/woff", "woff"),
        [0, 1, 0, 0, ..] => ("font/ttf", "ttf"),
        [b'O', b'T', b'T', b'O', ..] => ("font/otf", "otf"),
        _ if head.starts_with("<svg") || (head.starts_with("<?xml") && head.contains("<svg")) => ("image/svg+xml", "svg"),
        _ => return None,
    })
}

pub(crate) fn valid_file(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_hexdigit()) && ext.len() <= 5 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn defaults() -> Value {
    json!({
        "siteName": "Causerie",
        "colors": { "brand": "#1f7a8c", "accent": "#f2a541", "sidebarBg": "#1d2b36", "sidebarText": "#c9d4dc" },
        "font": "system",
        "fontName": "",
        "files": {},
        "login": { "title": "", "text": "" },
        "home": { "title": "", "text": "", "links": [], "roomIds": [] },
    })
}

/// Réglages enregistrés, complétés par les valeurs par défaut.
/// Nom de l'instance (« Causerie » par défaut).
pub async fn site_name(state: &AppState) -> String {
    stored(state).await.ok().and_then(|b| b["siteName"].as_str().map(str::to_string)).filter(|s| !s.is_empty()).unwrap_or_else(|| "Causerie".into())
}

async fn stored(state: &AppState) -> AppResult<Value> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'branding'")
        .fetch_optional(&state.db)
        .await?;
    let mut out = defaults();
    if let Some(saved) = raw.and_then(|r| serde_json::from_str::<Value>(&r).ok()) {
        merge(&mut out, &saved);
    }
    Ok(out)
}

fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => merge(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, o) => *b = o.clone(),
    }
}

async fn save(state: &AppState, value: &Value) -> AppResult<()> {
    sqlx::query("INSERT INTO site_settings (name, value) VALUES ('branding', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
        .bind(value.to_string())
        .execute(&state.db)
        .await?;
    Ok(())
}

/// Ce que tout le monde peut voir, même avant de se connecter (pas l'écran d'accueil).
fn public(b: &Value) -> Value {
    let url = |slot: &str| b["files"][slot].as_str().map(|f| format!("/api/branding/files/{f}"));
    json!({
        "siteName": b["siteName"],
        "colors": b["colors"],
        "font": b["font"],
        "fontName": b["fontName"],
        "logoUrl": url("logo"),
        "faviconUrl": url("favicon"),
        "backgroundUrl": url("background"),
        "fontUrl": url("font"),
        "login": b["login"],
    })
}

async fn announce(state: &AppState, b: &Value) {
    state.hub.broadcast(&json!({ "type": "branding.updated", "branding": public(b) })).await;
}

/// GET /api/branding (sans session)
pub async fn get(State(state): State<AppState>) -> AppResult<Json<Value>> {
    Ok(Json(public(&stored(&state).await?)))
}

/// GET /api/branding/home : écran d'accueil, avec les canaux conseillés que l'on peut voir.
pub async fn home(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let b = stored(&state).await?;
    let ids: Vec<i64> = b["home"]["roomIds"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
    let mut rooms = Vec::new();
    for id in ids {
        let row: Option<(i64, String, String, i64, bool)> = sqlx::query_as(
            "SELECT r.id, r.name, r.topic,
               (SELECT COUNT(*) FROM room_members m WHERE m.room_id = r.id),
               EXISTS(SELECT 1 FROM room_members m WHERE m.room_id = r.id AND m.user_id = ?)
             FROM rooms r WHERE r.id = ? AND r.type = 'public' AND r.archived = FALSE",
        )
        .bind(user.id)
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
        // Un invité ne voit que les canaux où il se trouve déjà.
        if let Some((id, name, topic, members, joined)) = row.filter(|r| r.4 || !user.is_guest()) {
            rooms.push(json!({ "id": id, "name": name, "topic": topic, "memberCount": members, "joined": joined }));
        }
    }
    Ok(Json(json!({
        "title": b["home"]["title"],
        "text": b["home"]["text"],
        "links": b["home"]["links"],
        "rooms": rooms,
    })))
}

/// GET /api/admin/branding : tous les réglages (pour l'écran d'administration).
pub async fn admin_get(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let b = stored(&state).await?;
    let mut out = public(&b);
    out["home"] = b["home"].clone();
    Ok(Json(out))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrandingInput {
    site_name: Option<String>,
    colors: Option<Colors>,
    font: Option<String>,
    login: Option<Texts>,
    home: Option<Home>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Colors {
    brand: String,
    accent: String,
    sidebar_bg: String,
    sidebar_text: String,
}

#[derive(Deserialize)]
pub struct Texts {
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Home {
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    room_ids: Vec<i64>,
}

#[derive(Deserialize)]
pub struct Link {
    label: String,
    url: String,
}

fn color(value: &str, field: &str) -> AppResult<String> {
    let v = value.trim().to_ascii_lowercase();
    if v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(v)
    } else {
        Err(AppError::bad_request(format!("Couleur invalide ({field}) : attendue sous la forme #1f7a8c")))
    }
}

/// PUT /api/admin/branding
pub async fn update(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: BrandingInput = parse(&body)?;
    let mut b = stored(&state).await?;
    if let Some(name) = &input.site_name {
        let name = trimmed(name, 40, "Nom")?;
        b["siteName"] = json!(if name.is_empty() { "Causerie".to_string() } else { name });
    }
    if let Some(c) = &input.colors {
        b["colors"] = json!({
            "brand": color(&c.brand, "principale")?,
            "accent": color(&c.accent, "d'accent")?,
            "sidebarBg": color(&c.sidebar_bg, "fond de la barre latérale")?,
            "sidebarText": color(&c.sidebar_text, "texte de la barre latérale")?,
        });
    }
    if let Some(f) = &input.font {
        if !FONTS.contains(&f.as_str()) {
            fail!(bad_request, "Police inconnue");
        }
        if f == "custom" && b["files"]["font"].is_null() {
            fail!(bad_request, "Envoyez d'abord le fichier de la police");
        }
        b["font"] = json!(f);
    }
    if let Some(l) = &input.login {
        b["login"] = json!({ "title": trimmed(&l.title, 80, "Titre")?, "text": trimmed(&l.text, 1000, "Texte")? });
    }
    if let Some(h) = &input.home {
        if h.links.len() > 12 || h.room_ids.len() > 12 {
            fail!(bad_request, "12 liens et 12 canaux au plus");
        }
        let mut links = Vec::new();
        for l in &h.links {
            let label = trimmed(&l.label, 60, "Libellé du lien")?;
            let url = trimmed(&l.url, 500, "Adresse du lien")?;
            if label.is_empty() && url.is_empty() {
                continue;
            }
            if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:")) {
                fail!(bad_request, "Adresse de lien invalide : {url}");
            }
            links.push(json!({ "label": if label.is_empty() { url.clone() } else { label }, "url": url }));
        }
        b["home"] = json!({
            "title": trimmed(&h.title, 80, "Titre")?,
            "text": trimmed(&h.text, 4000, "Texte")?,
            "links": links,
            "roomIds": h.room_ids,
        });
    }
    save(&state, &b).await?;
    announce(&state, &b).await;
    admin_get(State(state), _admin).await
}

/// POST /api/admin/branding/{slot} (multipart, champ « file »)
pub async fn upload(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(slot): Path<String>,
    mut multipart: Multipart,
) -> AppResult<Json<Value>> {
    let Some(&(slot, max, font)) = SLOTS.iter().find(|s| s.0 == slot) else { fail!(not_found, "Emplacement inconnu") };
    let mut data = Vec::new();
    let mut original = String::new();
    while let Some(mut field) = multipart.next_field().await.map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))? {
        if field.name() != Some("file") {
            continue;
        }
        original = field.file_name().unwrap_or("").chars().take(80).collect();
        while let Some(chunk) = field.chunk().await.map_err(|e| AppError::bad_request(format!("Envoi invalide : {e}")))? {
            if data.len() + chunk.len() > max {
                let limit = if max < 1024 * 1024 { format!("{} Ko", max / 1024) } else { format!("{} Mo", max / 1024 / 1024) };
                fail!(payload_too_large, "Fichier trop lourd ({limit} au plus)");
            }
            data.extend_from_slice(&chunk);
        }
        break;
    }
    let Some((mime, ext)) = sniff(&data) else { fail!(bad_request, "Format non reconnu") };
    if font != mime.starts_with("font/") {
        if font {
            fail!(bad_request, "Police attendue (WOFF2, WOFF, TTF ou OTF)");
        }
        fail!(bad_request, "Image attendue (PNG, JPEG, WebP, GIF, SVG ou ICO)");
    }
    let mut raw = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut raw);
    let name = format!("{}.{ext}", hex::encode(raw));
    tokio::fs::create_dir_all(dir(&state)).await?;
    tokio::fs::write(dir(&state).join(&name), &data).await?;

    let mut b = stored(&state).await?;
    let old = b["files"][slot].as_str().map(str::to_string);
    b["files"][slot] = json!(name);
    if font {
        // Nom de la police d'après le fichier : « Marianne-Regular.woff2 » → « Marianne ».
        let family = original.rsplit_once('.').map(|(s, _)| s).unwrap_or(&original);
        let family = family.split(['-', '_']).next().unwrap_or("").trim();
        b["fontName"] = json!(if family.is_empty() { "Police personnalisée" } else { family });
        b["font"] = json!("custom");
    }
    save(&state, &b).await?;
    if let Some(old) = old.filter(|o| valid_file(o)) {
        let _ = tokio::fs::remove_file(dir(&state).join(old)).await;
    }
    announce(&state, &b).await;
    admin_get(State(state), admin).await
}

/// DELETE /api/admin/branding/{slot}
pub async fn remove(State(state): State<AppState>, admin: AdminUser, Path(slot): Path<String>) -> AppResult<Json<Value>> {
    if !SLOTS.iter().any(|s| s.0 == slot) {
        fail!(not_found, "Emplacement inconnu");
    }
    let mut b = stored(&state).await?;
    if let Some(old) = b["files"][&slot].as_str().filter(|o| valid_file(o)) {
        let _ = tokio::fs::remove_file(dir(&state).join(old)).await;
    }
    b["files"].as_object_mut().map(|f| f.remove(&slot));
    if slot == "font" && b["font"] == "custom" {
        b["font"] = json!("system");
        b["fontName"] = json!("");
    }
    save(&state, &b).await?;
    announce(&state, &b).await;
    admin_get(State(state), admin).await
}

/// GET /api/branding/files/{name} (sans session)
pub async fn file(State(state): State<AppState>, Path(name): Path<String>) -> AppResult<Response> {
    if !valid_file(&name) {
        fail!(not_found, "Fichier introuvable");
    }
    let data = tokio::fs::read(dir(&state).join(&name)).await.map_err(|_| AppError::not_found("Fichier introuvable"))?;
    let Some((mime, _)) = sniff(&data) else { fail!(not_found, "Fichier introuvable") };
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox"),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
        data,
    )
        .into_response())
}
