//! Synchronisation des équipes avec le fournisseur d'identité (SSO), sans attendre que chacun se
//! reconnecte : périodique, ou lancée à la main par un administrateur.
//!
//! Trois méthodes, de la plus fiable à la plus générique :
//! - **Keycloak** : son API d'administration, avec le compte de service du client (rôle
//!   `view-users` du client `realm-management`). Lit les groupes ou les rôles de chaque personne ;
//! - **Casdoor** : son API (`/api/get-user`), avec l'identifiant et le secret de l'application ;
//! - **jeton de renouvellement** (tout fournisseur OpenID Connect) : le jeton reçu à la connexion
//!   sert à redemander un jeton d'identité à jour. Demande en général la portée `offline_access`,
//!   et ne couvre que les personnes qui se sont connectées depuis l'activation.
//!
//! « Automatique » choisit Keycloak ou Casdoor d'après l'adresse du fournisseur, et se rabat sur
//! le jeton de renouvellement si l'API refuse l'accès.

use std::sync::Mutex;

use axum::{body::Bytes, extract::State, http::StatusCode, response::{IntoResponse, Response}, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{groups, parse, sso};
use crate::{
    auth::AdminUser,
    config::OidcConfig,
    error::{AppError, AppResult},
    fail,
    state::{now_ms, AppState},
};

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// auto | keycloak | casdoor | refresh
    #[serde(default = "auto")]
    method: String,
    /// Minutes entre deux synchronisations ; 0 : seulement à la main.
    #[serde(default)]
    interval_minutes: i64,
}

fn auto() -> String {
    "auto".into()
}

pub async fn settings(state: &AppState) -> AppResult<Settings> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'sso_sync'").fetch_optional(&state.db).await?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Settings { method: auto(), interval_minutes: 0 }))
}

/// Faut-il garder le jeton de renouvellement reçu à la connexion ?
pub async fn keeps_refresh_tokens(state: &AppState) -> bool {
    settings(state).await.is_ok_and(|s| matches!(s.method.as_str(), "auto" | "refresh"))
}

/// Enregistre (ou remplace) le jeton de renouvellement d'un compte.
pub async fn store_refresh_token(state: &AppState, user_id: i64, token: &str) {
    let r = sqlx::query("INSERT INTO sso_tokens (user_id, refresh_token, updated_at) VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE refresh_token = VALUES(refresh_token), updated_at = VALUES(updated_at)")
        .bind(user_id)
        .bind(token)
        .bind(now_ms())
        .execute(&state.db)
        .await;
    if let Err(e) = r {
        tracing::warn!("SSO : jeton de renouvellement non enregistré (compte {user_id}) : {e}");
    }
}

/* État ------------------------------------------------------------------------------ */

struct Run {
    running: bool,
    progress: String,
    last_started: i64,
}

static RUN: Mutex<Run> = Mutex::new(Run { running: false, progress: String::new(), last_started: 0 });

fn progress(text: String) {
    RUN.lock().unwrap().progress = text;
}

async fn last_report(state: &AppState) -> Option<Value> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'sso_sync_report'").fetch_optional(&state.db).await.ok()?;
    raw.and_then(|r| serde_json::from_str(&r).ok())
}

/* Méthodes -------------------------------------------------------------------------- */

#[derive(Clone, Copy, PartialEq)]
enum Method {
    Keycloak,
    Casdoor,
    Refresh,
}

impl Method {
    fn label(self) -> &'static str {
        match self {
            Method::Keycloak => "keycloak",
            Method::Casdoor => "casdoor",
            Method::Refresh => "refresh",
        }
    }
}

fn detect(cfg: &OidcConfig, doc: &Value) -> Method {
    if cfg.issuer.contains("/realms/") {
        Method::Keycloak
    } else if doc["token_endpoint"].as_str().is_some_and(|t| t.ends_with("/api/login/oauth/access_token")) {
        Method::Casdoor
    } else {
        Method::Refresh
    }
}

/// Résultat pour une personne.
enum Outcome {
    /// Champs lus chez le fournisseur, à donner à la synchronisation des équipes.
    Claims(&'static str, Vec<Value>),
    /// Rien à faire pour cette personne, et pourquoi.
    Skipped(String),
}

/// Erreur qui touche tout le monde (accès refusé à l'API…) : inutile de continuer avec cette méthode.
struct Fatal(String);

/// Range `names` dans un objet, à l'endroit du champ configuré (« groups », « realm_access.roles »…).
fn as_claims(claim: &str, names: Vec<String>) -> Value {
    let mut v = json!(names);
    for part in claim.rsplit('.') {
        v = json!({ part: v });
    }
    v
}

fn wants_roles(claim: &str) -> bool {
    claim.to_lowercase().contains("role")
}

async fn read_json(resp: reqwest::Response) -> Result<Value, String> {
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("réponse illisible : {e}"))
}

/// Jeton du compte de service Keycloak (« client credentials »).
async fn keycloak_token(cfg: &OidcConfig, doc: &Value) -> Result<String, Fatal> {
    let resp = sso::CLIENT
        .post(doc["token_endpoint"].as_str().unwrap_or_default())
        .form(&[("grant_type", "client_credentials"), ("client_id", cfg.client_id.as_str()), ("client_secret", cfg.client_secret.as_str())])
        .send()
        .await
        .map_err(|e| Fatal(format!("Keycloak injoignable : {e}")))?;
    let status = resp.status();
    let body = read_json(resp).await.unwrap_or(Value::Null);
    match body["access_token"].as_str() {
        Some(t) if status.is_success() => Ok(t.to_string()),
        _ => Err(Fatal(format!(
            "Keycloak refuse le compte de service du client « {} » ({status} {}). Dans Keycloak : Clients → {} → Settings → cochez « Service accounts roles ».",
            cfg.client_id,
            body["error_description"].as_str().or(body["error"].as_str()).unwrap_or(""),
            cfg.client_id
        ))),
    }
}

async fn keycloak_user(cfg: &OidcConfig, token: &str, claim: &str, subject: &str) -> Result<Outcome, Fatal> {
    let admin = cfg.issuer.replacen("/realms/", "/admin/realms/", 1);
    let path = if wants_roles(claim) { "role-mappings/realm/composite" } else { "groups?briefRepresentation=true&max=1000" };
    let url = format!("{admin}/users/{subject}/{path}");
    let resp = sso::CLIENT.get(&url).bearer_auth(token).send().await.map_err(|e| Fatal(format!("Keycloak injoignable : {e}")))?;
    match resp.status() {
        StatusCode::NOT_FOUND => return Ok(Outcome::Skipped("compte introuvable dans Keycloak".into())),
        StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => {
            return Err(Fatal(format!(
                "Keycloak refuse la lecture des comptes ({}). Dans Keycloak : Clients → {} → Service account roles → Assign role → client « realm-management » → « view-users » (et, sur les versions récentes, le même rôle dans Client scopes → {}-dedicated → Scope).",
                resp.status(),
                cfg.client_id,
                cfg.client_id
            )))
        }
        s if !s.is_success() => return Ok(Outcome::Skipped(format!("Keycloak a répondu {s}"))),
        _ => {}
    }
    let list = read_json(resp).await.map_err(Fatal)?;
    tracing::debug!("SSO synchro : Keycloak {url} : {list}");
    let key = if wants_roles(claim) { "name" } else { "path" };
    let names: Vec<String> = list.as_array().map(|l| l.iter().filter_map(|g| g[key].as_str().or(g["name"].as_str())).map(String::from).collect()).unwrap_or_default();
    Ok(Outcome::Claims("annuaire Keycloak", vec![as_claims(claim, names)]))
}

async fn casdoor_user(cfg: &OidcConfig, claim: &str, subject: &str) -> Result<Outcome, Fatal> {
    let url = format!("{}/api/get-user", cfg.issuer);
    let resp = sso::CLIENT
        .get(&url)
        .query(&[("userId", subject)])
        .basic_auth(&cfg.client_id, Some(&cfg.client_secret))
        .send()
        .await
        .map_err(|e| Fatal(format!("Casdoor injoignable : {e}")))?;
    let status = resp.status();
    let body = read_json(resp).await.unwrap_or(Value::Null);
    tracing::debug!("SSO synchro : Casdoor {url} ({subject}) : {body}");
    if !status.is_success() || body["status"].as_str() != Some("ok") {
        return Err(Fatal(format!(
            "Casdoor refuse la lecture des comptes ({status} {}). Vérifiez l'identifiant et le secret de l'application.",
            body["msg"].as_str().unwrap_or("")
        )));
    }
    let user = &body["data"];
    if !user.is_object() {
        return Ok(Outcome::Skipped("compte introuvable dans Casdoor".into()));
    }
    let names: Vec<String> = if wants_roles(claim) {
        user["roles"].as_array().map(|l| l.iter().filter_map(|r| r["name"].as_str().or(r.as_str())).map(String::from).collect()).unwrap_or_default()
    } else {
        user["groups"].as_array().map(|l| l.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
    };
    Ok(Outcome::Claims("annuaire Casdoor", vec![as_claims(claim, names)]))
}

/// Plan B : redemande un jeton d'identité avec le jeton de renouvellement gardé à la connexion.
async fn refresh_user(state: &AppState, cfg: &OidcConfig, doc: &Value, user_id: i64, subject: &str) -> Result<Outcome, Fatal> {
    let stored: Option<String> = sqlx::query_scalar("SELECT refresh_token FROM sso_tokens WHERE user_id = ?")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| Fatal(e.to_string()))?;
    let Some(stored) = stored else {
        return Ok(Outcome::Skipped("pas de jeton de renouvellement : la personne doit se reconnecter une fois par le SSO".into()));
    };
    let resp = sso::CLIENT
        .post(doc["token_endpoint"].as_str().unwrap_or_default())
        .form(&[("grant_type", "refresh_token"), ("refresh_token", stored.as_str()), ("client_id", cfg.client_id.as_str()), ("client_secret", cfg.client_secret.as_str())])
        .send()
        .await
        .map_err(|e| Fatal(format!("fournisseur injoignable : {e}")))?;
    let status = resp.status();
    let tokens = read_json(resp).await.unwrap_or(Value::Null);
    if !status.is_success() {
        let why = tokens["error_description"].as_str().or(tokens["error"].as_str()).unwrap_or("").to_string();
        if status == StatusCode::BAD_REQUEST || status == StatusCode::UNAUTHORIZED {
            // Jeton expiré ou révoqué : il ne servira plus.
            let _ = sqlx::query("DELETE FROM sso_tokens WHERE user_id = ?").bind(user_id).execute(&state.db).await;
            return Ok(Outcome::Skipped(format!("jeton de renouvellement refusé ({why}) : la personne doit se reconnecter par le SSO")));
        }
        return Ok(Outcome::Skipped(format!("le fournisseur a répondu {status} {why}")));
    }
    if let Some(new) = tokens["refresh_token"].as_str().filter(|t| *t != stored) {
        store_refresh_token(state, user_id, new).await;
    }
    let mut sources = Vec::new();
    if let Some(claims) = tokens["id_token"].as_str().and_then(sso::jwt_payload) {
        // Reçu directement du fournisseur en HTTPS ; on vérifie tout de même qu'il parle de la même personne.
        if claims["sub"].as_str() != Some(subject) {
            return Ok(Outcome::Skipped("le fournisseur a renvoyé une autre identité".into()));
        }
        sources.push(claims);
    }
    if let Some(access) = tokens["access_token"].as_str() {
        if let Some(info) = sso::userinfo(doc, access).await.filter(|i| i["sub"].as_str().is_none_or(|s| s == subject)) {
            sources.push(info);
        }
        if let Some(payload) = sso::jwt_payload(access).filter(|p| p["sub"].as_str().is_none_or(|s| s == subject)) {
            sources.push(payload);
        }
    }
    if sources.is_empty() {
        return Ok(Outcome::Skipped("le fournisseur n'a renvoyé aucune information sur le compte".into()));
    }
    Ok(Outcome::Claims("fournisseur (jeton renouvelé)", sources))
}

/* Passe complète -------------------------------------------------------------------- */

async fn team_names(state: &AppState, user_id: i64) -> Vec<String> {
    sqlx::query_scalar("SELECT g.name FROM group_members m JOIN user_groups g ON g.id = m.group_id WHERE m.user_id = ? AND m.source = 'sso' ORDER BY g.name")
        .bind(user_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
}

async fn run(state: &AppState, trigger: &str) -> Result<Value, String> {
    let cfg = sso::current(state).await.map_err(|e| e.message)?.ok_or("Le SSO n'est pas configuré")?;
    let doc = sso::discovery(&cfg).await.map_err(|e| e.message)?;
    let wanted = settings(state).await.map_err(|e| e.message)?.method;
    let mut method = match wanted.as_str() {
        "keycloak" => Method::Keycloak,
        "casdoor" => Method::Casdoor,
        "refresh" => Method::Refresh,
        _ => detect(&cfg, &doc),
    };
    if method == Method::Keycloak && !cfg.issuer.contains("/realms/") {
        return Err("L'adresse du fournisseur ne ressemble pas à celle d'un Keycloak (…/realms/NOM) : choisissez une autre méthode".into());
    }
    let claim = groups::sso_claim(state).await.map_err(|e| e.message)?;
    let issuer = doc["issuer"].as_str().unwrap_or(&cfg.issuer).trim_end_matches('/').to_string();
    let people: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT i.subject, i.user_id, u.username FROM user_identities i JOIN users u ON u.id = i.user_id
         WHERE TRIM(TRAILING '/' FROM i.issuer) = ? AND u.disabled = FALSE ORDER BY u.username",
    )
    .bind(&issuer)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    tracing::info!("SSO synchro ({trigger}) : {} compte(s) relié(s) à {issuer}, méthode {}", people.len(), method.label());

    let mut notes: Vec<String> = Vec::new();
    let mut token = String::new();
    if method == Method::Keycloak {
        match keycloak_token(&cfg, &doc).await {
            Ok(t) => token = t,
            Err(Fatal(why)) if wanted == "auto" => {
                tracing::warn!("SSO synchro : {why} — repli sur les jetons de renouvellement");
                notes.push(why);
                method = Method::Refresh;
            }
            Err(Fatal(why)) => return Err(why),
        }
    }

    let (mut changed, mut unchanged, mut skipped) = (0, 0, 0);
    // Raisons de non-synchronisation, regroupées : une ligne de journal par raison, pas par compte.
    let mut reasons: Vec<(String, Vec<String>)> = Vec::new();
    let mut details: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < people.len() {
        let (subject, user_id, username) = &people[i];
        progress(format!("{} / {} : {username}", i + 1, people.len()));
        let outcome = match method {
            Method::Keycloak => keycloak_user(&cfg, &token, &claim, subject).await,
            Method::Casdoor => casdoor_user(&cfg, &claim, subject).await,
            Method::Refresh => refresh_user(state, &cfg, &doc, *user_id, subject).await,
        };
        let outcome = match outcome {
            Ok(o) => o,
            // L'API refuse : en automatique, on recommence tout le monde avec le plan B.
            Err(Fatal(why)) if wanted == "auto" && method != Method::Refresh => {
                tracing::warn!("SSO synchro : {why} — repli sur les jetons de renouvellement");
                notes.push(why);
                method = Method::Refresh;
                (changed, unchanged, skipped, i) = (0, 0, 0, 0);
                details.clear();
                reasons.clear();
                continue;
            }
            Err(Fatal(why)) => return Err(why),
        };
        i += 1;
        match outcome {
            Outcome::Skipped(why) => {
                skipped += 1;
                tracing::debug!("SSO synchro : {username} : {why}, équipes inchangées");
                match reasons.iter_mut().find(|(r, _)| *r == why) {
                    Some((_, who)) => who.push(username.clone()),
                    None => reasons.push((why.clone(), vec![username.clone()])),
                }
                details.push(json!({ "username": username, "status": "skipped", "reason": why }));
            }
            Outcome::Claims(label, sources) => {
                let before = team_names(state, *user_id).await;
                let refs: Vec<(&str, &Value)> = sources.iter().map(|s| (label, s)).collect();
                match groups::sync_sso(state, *user_id, username, &refs).await {
                    Ok(report) if !report.found => {
                        skipped += 1;
                        details.push(json!({ "username": username, "status": "skipped", "reason": format!("champ « {claim} » absent de la réponse du fournisseur") }));
                    }
                    Ok(report) => {
                        let after = team_names(state, *user_id).await;
                        if after == before {
                            unchanged += 1;
                        } else {
                            changed += 1;
                            tracing::info!("SSO synchro : {username} : équipes [{}] → [{}]", before.join(", "), after.join(", "));
                            details.push(json!({ "username": username, "status": "changed", "before": before, "after": after, "received": report.received }));
                        }
                    }
                    Err(e) => {
                        skipped += 1;
                        tracing::error!("SSO synchro : {username} : {}", e.message);
                        details.push(json!({ "username": username, "status": "skipped", "reason": e.message }));
                    }
                }
            }
        }
    }
    for (why, who) in &reasons {
        let shown = who.iter().take(10).cloned().collect::<Vec<_>>().join(", ");
        let more = if who.len() > 10 { format!(" et {} autres", who.len() - 10) } else { String::new() };
        tracing::warn!("SSO synchro : {} compte(s) non synchronisé(s), équipes inchangées — {why} : {shown}{more}", who.len());
    }
    details.truncate(300);
    tracing::info!("SSO synchro ({trigger}) terminée : {changed} modifié(s), {unchanged} inchangé(s), {skipped} non synchronisé(s)");
    Ok(json!({
        "at": now_ms(), "trigger": trigger, "method": method.label(), "total": people.len(),
        "changed": changed, "unchanged": unchanged, "skipped": skipped, "details": details, "notes": notes,
    }))
}

/// Lance une passe si aucune ne tourne. Renvoie `false` si une passe est déjà en cours.
pub fn start(state: AppState, trigger: &'static str) -> bool {
    {
        let mut r = RUN.lock().unwrap();
        if r.running {
            return false;
        }
        r.running = true;
        r.progress = "Démarrage".into();
        r.last_started = now_ms();
    }
    tokio::spawn(async move {
        let report = match run(&state, trigger).await {
            Ok(r) => r,
            Err(why) => {
                tracing::error!("SSO synchro ({trigger}) : {why}");
                json!({ "at": now_ms(), "trigger": trigger, "error": why })
            }
        };
        let saved = sqlx::query("INSERT INTO site_settings (name, value) VALUES ('sso_sync_report', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
            .bind(report.to_string())
            .execute(&state.db)
            .await;
        if let Err(e) = saved {
            tracing::warn!("SSO synchro : compte rendu non enregistré : {e}");
        }
        RUN.lock().unwrap().running = false;
    });
    true
}

/// Appelée chaque minute : lance la passe périodique quand son heure est venue.
pub async fn tick(state: &AppState) {
    let Ok(s) = settings(state).await else { return };
    if s.interval_minutes <= 0 || !matches!(sso::current(state).await, Ok(Some(_))) {
        return;
    }
    let last = {
        let r = RUN.lock().unwrap();
        if r.running {
            return;
        }
        r.last_started
    };
    // Après un redémarrage, la dernière passe connue est celle du compte rendu.
    let last = if last > 0 { last } else { last_report(state).await.and_then(|r| r["at"].as_i64()).unwrap_or(0) };
    if now_ms() - last >= s.interval_minutes * 60_000 {
        start(state.clone(), "périodique");
    }
}

/* Administration -------------------------------------------------------------------- */

async fn status_json(state: &AppState) -> AppResult<Value> {
    let s = settings(state).await?;
    let (running, progress) = {
        let r = RUN.lock().unwrap();
        (r.running, r.progress.clone())
    };
    let cfg = sso::current(state).await?;
    let detected = match &cfg {
        Some(c) => sso::discovery(c).await.ok().map(|doc| detect(c, &doc).label()),
        None => None,
    };
    let (linked, with_token): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(DISTINCT user_id) FROM user_identities), (SELECT COUNT(*) FROM sso_tokens)",
    )
    .fetch_one(&state.db)
    .await?;
    Ok(json!({
        "method": s.method, "intervalMinutes": s.interval_minutes, "configured": cfg.is_some(), "detected": detected,
        "running": running, "progress": progress, "report": last_report(state).await,
        "linked": linked, "withToken": with_token,
        "hasOfflineAccess": cfg.is_some_and(|c| c.scopes.split_whitespace().any(|x| x == "offline_access")),
    }))
}

/// GET /api/admin/sso/sync
pub async fn admin_get(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    Ok(Json(status_json(&state).await?))
}

/// PUT /api/admin/sso/sync : méthode et fréquence.
pub async fn admin_save(State(state): State<AppState>, AdminUser(admin): AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: Settings = parse(&body)?;
    if !["auto", "keycloak", "casdoor", "refresh"].contains(&input.method.as_str()) {
        fail!(bad_request, "Méthode de synchronisation inconnue");
    }
    if input.interval_minutes != 0 && !(5..=10_080).contains(&input.interval_minutes) {
        fail!(bad_request, "Fréquence : entre 5 minutes et 7 jours, ou 0 pour désactiver");
    }
    sqlx::query("INSERT INTO site_settings (name, value) VALUES ('sso_sync', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
        .bind(serde_json::to_string(&input).expect("json"))
        .execute(&state.db)
        .await?;
    if !matches!(input.method.as_str(), "auto" | "refresh") {
        // Les jetons de renouvellement ne servent plus : on ne garde pas de secret inutile.
        sqlx::query("DELETE FROM sso_tokens").execute(&state.db).await?;
    }
    tracing::info!("SSO synchro : réglée par {} (méthode {}, toutes les {} min)", admin.username, input.method, input.interval_minutes);
    super::audit::log(&state, admin.id, "sso.sync_settings", &input.method, json!({ "intervalMinutes": input.interval_minutes })).await;
    Ok(Json(status_json(&state).await?))
}

/// POST /api/admin/sso/sync : synchronise tout le monde maintenant (en arrière-plan).
pub async fn admin_run(State(state): State<AppState>, AdminUser(admin): AdminUser) -> AppResult<Response> {
    if sso::current(&state).await?.is_none() {
        fail!(bad_request, "Le SSO n'est pas configuré");
    }
    if !start(state.clone(), "manuel") {
        return Err(AppError::new(StatusCode::CONFLICT, "Une synchronisation est déjà en cours"));
    }
    tracing::info!("SSO synchro : lancée à la main par {}", admin.username);
    super::audit::log(&state, admin.id, "sso.sync_run", "", json!({})).await;
    Ok((StatusCode::ACCEPTED, Json(status_json(&state).await?)).into_response())
}
