//! Aperçus de liens : titre, description et image d'une page partagée.
//!
//! Le serveur lit la page à la place des utilisateurs. Protections :
//! - seulement http/https sur les ports 80 et 443 ;
//! - l'adresse est résolue ici, et toutes ses IP doivent être publiques (pas de réseau interne,
//!   pas de localhost) ; la connexion se fait ensuite sur ces IP-là (pas de « DNS rebinding ») ;
//! - les redirections sont suivies à la main et revérifiées à chaque étape ;
//! - délai et taille limités ; résultats gardés en cache.
//! L'image passe aussi par le serveur : le site lié ne voit jamais l'adresse IP des utilisateurs.

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    auth::AuthUser,
    error::AppResult,
    fail,
    state::{now_ms, AppState},
};

const PAGE_MAX: usize = 512 * 1024;
const IMAGE_MAX: usize = 3 * 1024 * 1024;
const FRESH_OK: i64 = 24 * 3600 * 1000;
const FRESH_FAIL: i64 = 3600 * 1000;
/// L'état d'un ticket change vite : relu au bout de 10 minutes.
const FRESH_TICKET: i64 = 10 * 60 * 1000;

/// Adresse joignable depuis Internet (et non réseau privé, local, réservé…).
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_documentation()
                || a.is_unspecified()
                || a.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 (CGNAT)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18.0.0/15
                || o[0] >= 240)
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let s = a.segments();
            !(a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // fc00::/7 (privé)
                || (s[0] & 0xffc0) == 0xfe80 // fe80::/10 (lien local)
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || s[0] == 0x2002 // 6to4 (embarque une IPv4)
                || (s[0] == 0x0064 && s[1] == 0xff9b)) // NAT64
        }
    }
}

struct Fetched {
    url: reqwest::Url,
    content_type: String,
    body: Vec<u8>,
}

/// Télécharge une adresse publique, au plus `max` octets, en suivant au plus 3 redirections.
async fn fetch_public(raw: &str, max: usize, accept: &str) -> Result<Fetched, String> {
    let mut url = reqwest::Url::parse(raw).map_err(|_| "adresse invalide")?;
    for _ in 0..4 {
        if !matches!(url.scheme(), "http" | "https") {
            return Err("protocole refusé".into());
        }
        let host = url.host_str().ok_or("hôte manquant")?.trim_matches(['[', ']']).to_string();
        let port = url.port_or_known_default().ok_or("port inconnu")?;
        if port != 80 && port != 443 {
            return Err("port refusé".into());
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|_| "nom introuvable")?
            .collect();
        if addrs.is_empty() || !addrs.iter().all(|a| is_public(a.ip())) {
            return Err("adresse non publique".into());
        }
        // La connexion se fait sur les IP vérifiées, pas sur une nouvelle résolution.
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(6))
            .user_agent("Mozilla/5.0 (compatible; CauserieBot/1.0; apercu de liens)")
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|e| e.to_string())?;
        let mut resp = client
            .get(url.clone())
            .header(header::ACCEPT, accept)
            .header(header::ACCEPT_LANGUAGE, "fr,en;q=0.8")
            .send()
            .await
            .map_err(|_| "page injoignable")?;
        if resp.status().is_redirection() {
            let location = resp
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("redirection sans destination")?;
            url = url.join(location).map_err(|_| "redirection invalide")?;
            continue;
        }
        if !resp.status().is_success() {
            return Err(format!("réponse {}", resp.status()));
        }
        let content_type = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| "lecture interrompue")? {
            body.extend_from_slice(&chunk);
            if body.len() >= max {
                body.truncate(max);
                break;
            }
        }
        return Ok(Fetched { url, content_type, body });
    }
    Err("trop de redirections".into())
}

fn decode_entities(s: &str) -> String {
    let re = Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos|nbsp|#39);").unwrap();
    re.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        let ch = match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            _ => e[1..].parse().ok().and_then(char::from_u32),
        };
        ch.map(String::from).unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

/// Texte propre : entités décodées, espaces resserrés, longueur bornée.
fn clean(s: &str, max: usize) -> String {
    let text = decode_entities(s).split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > max {
        format!("{}…", text.chars().take(max - 1).collect::<String>().trim_end())
    } else {
        text
    }
}

struct Meta {
    title: String,
    description: String,
    image: String,
    site: String,
}

fn parse_html(html: &str, base: &reqwest::Url) -> Meta {
    let head = match html.find("</head>") {
        Some(i) => &html[..i],
        None => html,
    };
    let meta_re = Regex::new(r"(?is)<meta\s[^>]*>").unwrap();
    let attr_re = Regex::new(r#"(?is)([a-z][a-z:_-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap();
    let mut found: Vec<(String, String)> = Vec::new();
    for m in meta_re.find_iter(head) {
        let mut key = None;
        let mut content = None;
        for a in attr_re.captures_iter(m.as_str()) {
            let name = a[1].to_ascii_lowercase();
            let value = a.get(2).or(a.get(3)).or(a.get(4)).map(|v| v.as_str().to_string()).unwrap_or_default();
            match name.as_str() {
                "property" | "name" => key = Some(value.to_ascii_lowercase()),
                "content" => content = Some(value),
                _ => {}
            }
        }
        if let (Some(k), Some(c)) = (key, content) {
            found.push((k, c));
        }
    }
    let get = |keys: &[&str]| keys.iter().find_map(|k| found.iter().find(|(fk, _)| fk == k).map(|(_, v)| v.clone()));
    let title_tag = Regex::new(r"(?is)<title[^>]*>(.*?)</title>")
        .unwrap()
        .captures(head)
        .map(|c| c[1].to_string());
    let image = get(&["og:image", "og:image:url", "twitter:image"])
        .and_then(|i| base.join(decode_entities(&i).trim()).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|u| u.to_string())
        .unwrap_or_default();
    Meta {
        title: clean(&get(&["og:title", "twitter:title"]).or(title_tag).unwrap_or_default(), 200),
        description: clean(&get(&["og:description", "description", "twitter:description"]).unwrap_or_default(), 300),
        image: if image.len() <= 2048 { image } else { String::new() },
        site: clean(&get(&["og:site_name"]).unwrap_or_else(|| base.host_str().unwrap_or("").trim_start_matches("www.").to_string()), 80),
    }
}

fn url_hash(url: &str) -> String {
    hex::encode(Sha256::digest(url.as_bytes()))
}

#[derive(sqlx::FromRow)]
struct PreviewRow {
    url: String,
    ok: bool,
    title: String,
    description: String,
    image: String,
    site: String,
    fetched_at: i64,
    info: Option<String>,
}

/// Ticket ou demande de fusion GitHub / GitLab : adresse de l'API publique qui donne son état.
struct Ticket {
    api: String,
    forge: &'static str,
    project: String,
    number: String,
    pull: bool,
}

fn ticket_of(url: &str) -> Option<Ticket> {
    let gh = Regex::new(r"^https://github\.com/([\w.-]+)/([\w.-]+)/(issues|pull)/(\d+)(?:[/?#].*)?$").unwrap();
    if let Some(c) = gh.captures(url) {
        // L'API « issues » de GitHub répond aussi pour les demandes de fusion (champ pull_request).
        let pull = &c[3] == "pull";
        return Some(Ticket {
            api: format!("https://api.github.com/repos/{}/{}/issues/{}", &c[1], &c[2], &c[4]),
            forge: "GitHub",
            project: format!("{}/{}", &c[1], &c[2]),
            number: c[4].to_string(),
            pull,
        });
    }
    // GitLab (gitlab.com ou instance publique) : …/groupe/projet/-/issues/12 ou /-/merge_requests/12.
    let gl = Regex::new(r"^https://([^/]+)/(.+?)/-/(issues|merge_requests)/(\d+)(?:[/?#].*)?$").unwrap();
    if let Some(c) = gl.captures(url) {
        let project = c[2].to_string();
        return Some(Ticket {
            api: format!("https://{}/api/v4/projects/{}/{}/{}", &c[1], crate::model::percent_encode(&project), &c[3], &c[4]),
            forge: "GitLab",
            project,
            number: c[4].to_string(),
            pull: &c[3] == "merge_requests",
        });
    }
    None
}

/// Lit l'état du ticket ; None si l'API ne répond pas (projet privé, limite atteinte…).
async fn fetch_ticket(t: &Ticket, url: &str) -> Option<PreviewRow> {
    let f = tokio::time::timeout(Duration::from_secs(8), fetch_public(&t.api, PAGE_MAX, "application/json"))
        .await
        .ok()?
        .ok()?;
    let v: Value = serde_json::from_slice(&f.body).ok()?;
    let title = v["title"].as_str()?;
    let raw_state = v["state"].as_str().unwrap_or("");
    let draft = v["draft"].as_bool().unwrap_or(false) || v["work_in_progress"].as_bool().unwrap_or(false);
    let pull = if t.forge == "GitHub" { v["pull_request"].is_object() } else { t.pull };
    let state = if v["merged"].as_bool() == Some(true)
        || v["merged_at"].as_str().is_some()
        || v["pull_request"]["merged_at"].as_str().is_some()
        || raw_state == "merged"
    {
        "merged"
    } else if raw_state == "closed" || raw_state == "locked" {
        if v["state_reason"].as_str() == Some("not_planned") { "not_planned" } else { "closed" }
    } else if draft {
        "draft"
    } else {
        "open"
    };
    let author = v["user"]["login"].as_str().or(v["author"]["username"].as_str()).unwrap_or("");
    let comments = v["comments"].as_i64().or(v["user_notes_count"].as_i64()).unwrap_or(0);
    let labels: Vec<String> = v["labels"]
        .as_array()
        .map(|a| a.iter().filter_map(|l| l["name"].as_str().or(l.as_str()).map(|s| clean(s, 40))).take(5).collect())
        .unwrap_or_default();
    let body = v["body"].as_str().or(v["description"].as_str()).unwrap_or("");
    let info = json!({
        "kind": if pull { "pull" } else { "issue" },
        "forge": t.forge,
        "project": t.project,
        "number": t.number,
        "state": state,
        "author": clean(author, 60),
        "comments": comments,
        "labels": labels,
    });
    Some(PreviewRow {
        url: url.to_string(),
        ok: true,
        title: clean(title, 200),
        description: clean(body, 300),
        image: String::new(),
        site: clean(&format!("{} · {}", t.forge, t.project), 80),
        fetched_at: now_ms(),
        info: Some(info.to_string()),
    })
}

/// Vidéo YouTube : titre, chaîne et vignette par le service oEmbed (la page elle-même est trop lourde).
async fn fetch_youtube(url: &str) -> Option<PreviewRow> {
    let u = reqwest::Url::parse(url).ok()?;
    let host = u.host_str()?.trim_start_matches("www.").trim_start_matches("m.").trim_start_matches("music.");
    if host != "youtube.com" && host != "youtu.be" {
        return None;
    }
    let api = format!("https://www.youtube.com/oembed?format=json&url={}", crate::model::percent_encode(url));
    let f = tokio::time::timeout(Duration::from_secs(8), fetch_public(&api, 64 * 1024, "application/json")).await.ok()?.ok()?;
    let v: Value = serde_json::from_slice(&f.body).ok()?;
    let image = v["thumbnail_url"].as_str().filter(|i| i.starts_with("https://") && i.len() <= 2048).unwrap_or("");
    Some(PreviewRow {
        url: url.to_string(),
        ok: true,
        title: clean(v["title"].as_str()?, 200),
        description: clean(v["author_name"].as_str().unwrap_or(""), 300),
        image: image.to_string(),
        site: "YouTube".into(),
        fetched_at: now_ms(),
        info: None,
    })
}

fn preview_json(hash: &str, row: &PreviewRow) -> Value {
    if !row.ok || (row.title.is_empty() && row.description.is_empty()) {
        return Value::Null;
    }
    json!({
        "url": row.url,
        "title": row.title,
        "description": row.description,
        "site": row.site,
        "image": (!row.image.is_empty()).then(|| format!("/api/previews/{hash}/image")),
        "ticket": row.info.as_deref().and_then(|i| serde_json::from_str::<Value>(i).ok()),
    })
}

#[derive(Deserialize)]
pub struct PreviewQuery {
    url: String,
}

/// GET /api/previews?url=… : aperçu d'une page (null s'il n'y en a pas).
/// Ménage horaire : aperçus et images de plus de 30 jours (ils seront redemandés au besoin).
pub async fn clean_old(state: &AppState) -> AppResult<()> {
    let limit = Duration::from_secs(30 * 86_400);
    sqlx::query("DELETE FROM link_previews WHERE fetched_at < ?").bind(now_ms() - limit.as_millis() as i64).execute(&state.db).await?;
    let Ok(mut dir) = tokio::fs::read_dir(state.config.data_dir.join("previews")).await else { return Ok(()) };
    while let Ok(Some(entry)) = dir.next_entry().await {
        let old = entry.metadata().await.ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > limit);
        if old {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
    Ok(())
}

pub async fn get(State(state): State<AppState>, user: AuthUser, Query(q): Query<PreviewQuery>) -> AppResult<Json<Value>> {
    // Chaque demande peut faire sortir le serveur sur Internet : 600 par heure et par personne.
    state.limits.take(&format!("preview:user:{}", user.id), 600, crate::limits::HOUR)?;
    if !state.config.link_previews {
        return Ok(Json(json!({ "preview": null, "disabled": true })));
    }
    let url = q.url.trim().to_string();
    if url.len() > 2048 || !(url.starts_with("http://") || url.starts_with("https://")) {
        fail!(bad_request, "Adresse invalide");
    }
    let hash = url_hash(&url);
    let cached: Option<PreviewRow> = sqlx::query_as(
        "SELECT url, ok, title, description, image, site, fetched_at, info FROM link_previews WHERE url_hash = ?",
    )
    .bind(&hash)
    .fetch_optional(&state.db)
    .await?;
    if let Some(row) = &cached {
        let fresh = if row.info.is_some() { FRESH_TICKET } else if row.ok { FRESH_OK } else { FRESH_FAIL };
        if now_ms() - row.fetched_at < fresh {
            return Ok(Json(json!({ "preview": preview_json(&hash, row) })));
        }
    }

    // Ticket GitHub / GitLab (son état, par l'API) ou vidéo YouTube (oEmbed) ; sinon, la page comme d'habitude.
    let ticket = match ticket_of(&url) {
        Some(t) => fetch_ticket(&t, &url).await,
        None => fetch_youtube(&url).await,
    };
    let fetched = if ticket.is_some() { Err(String::new()) } else { tokio::time::timeout(
        Duration::from_secs(8),
        fetch_public(&url, PAGE_MAX, "text/html,application/xhtml+xml;q=0.9,*/*;q=0.1"),
    )
    .await
    .unwrap_or_else(|_| Err("délai dépassé".into())) };
    let row = if let Some(t) = ticket { t } else { match fetched {
        Ok(f) if f.content_type.contains("html") => {
            let m = parse_html(&String::from_utf8_lossy(&f.body), &f.url);
            PreviewRow { url: url.clone(), ok: true, title: m.title, description: m.description, image: m.image, site: m.site, fetched_at: now_ms(), info: None }
        }
        other => {
            if let Err(e) = other {
                tracing::debug!("aperçu impossible pour {url} : {e}");
            }
            PreviewRow { url: url.clone(), ok: false, title: String::new(), description: String::new(), image: String::new(), site: String::new(), fetched_at: now_ms(), info: None }
        }
    } };
    sqlx::query(
        "REPLACE INTO link_previews (url_hash, url, ok, title, description, image, site, fetched_at, info) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&hash)
    .bind(&row.url)
    .bind(row.ok)
    .bind(&row.title)
    .bind(&row.description)
    .bind(&row.image)
    .bind(&row.site)
    .bind(row.fetched_at)
    .bind(&row.info)
    .execute(&state.db)
    .await?;
    // L'image a pu changer : on oublie l'ancienne copie.
    let _ = tokio::fs::remove_file(state.config.data_dir.join("previews").join(&hash)).await;
    Ok(Json(json!({ "preview": preview_json(&hash, &row) })))
}

fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// GET /api/previews/{hash}/image : l'image de l'aperçu, relayée et gardée en cache par le serveur.
pub async fn image(State(state): State<AppState>, Path(hash): Path<String>) -> Response {
    if !state.config.link_previews || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let dir = state.config.data_dir.join("previews");
    let path = dir.join(&hash);
    let bytes = match tokio::fs::read(&path).await {
        Ok(b) => b,
        Err(_) => {
            let image: Option<String> = sqlx::query_scalar("SELECT image FROM link_previews WHERE url_hash = ? AND ok = TRUE")
                .bind(&hash)
                .fetch_optional(&state.db)
                .await
                .ok()
                .flatten();
            let Some(image) = image.filter(|i| !i.is_empty()) else { return StatusCode::NOT_FOUND.into_response() };
            let fetched = tokio::time::timeout(Duration::from_secs(10), fetch_public(&image, IMAGE_MAX, "image/*"))
                .await
                .unwrap_or_else(|_| Err("délai dépassé".into()));
            let Ok(f) = fetched else { return StatusCode::NOT_FOUND.into_response() };
            // Image complète et d'un format connu seulement (pas de SVG, pas d'image tronquée).
            if f.body.len() >= IMAGE_MAX || image_mime(&f.body).is_none() {
                return StatusCode::NOT_FOUND.into_response();
            }
            let _ = tokio::fs::create_dir_all(&dir).await;
            let _ = tokio::fs::write(&path, &f.body).await;
            f.body
        }
    };
    let Some(mime) = image_mime(&bytes) else { return StatusCode::NOT_FOUND.into_response() };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=86400"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "sandbox"),
        ],
        Body::from(bytes),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresses_publiques() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "172.16.0.1", "169.254.169.254", "0.0.0.0", "100.64.1.1", "::1", "fd00::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip} devrait être refusée");
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip} devrait être acceptée");
        }
    }

    #[test]
    fn tickets_reconnus() {
        let t = ticket_of("https://github.com/rust-lang/rust/pull/123#issuecomment-1").unwrap();
        assert_eq!(t.api, "https://api.github.com/repos/rust-lang/rust/issues/123");
        assert!(t.pull);
        let t = ticket_of("https://gitlab.com/gitlab-org/gitlab/-/issues/42").unwrap();
        assert_eq!(t.api, "https://gitlab.com/api/v4/projects/gitlab-org%2Fgitlab/issues/42");
        assert!(ticket_of("https://github.com/rust-lang/rust").is_none());
    }

    #[test]
    fn lecture_des_balises() {
        let base = reqwest::Url::parse("https://www.exemple.fr/article/1").unwrap();
        let html = r#"<html><head><title>Titre &amp; page</title>
            <meta property="og:title" content="Le vrai titre">
            <meta name='description' content='Une description'>
            <meta content="/img/a.png" property="og:image"></head><body>…</body></html>"#;
        let m = parse_html(html, &base);
        assert_eq!(m.title, "Le vrai titre");
        assert_eq!(m.description, "Une description");
        assert_eq!(m.image, "https://www.exemple.fr/img/a.png");
        assert_eq!(m.site, "exemple.fr");
    }
}
