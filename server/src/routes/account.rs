//! Comptes : inscription, connexion, profil, administration, appareils push.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header::SET_COOKIE, StatusCode},
    response::{AppendHeaders, IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::MySqlConnection;

use super::{add_member, ok, parse, trimmed, USERNAME_RE};
use crate::{
    auth::{clear_cookie, create_session, hash_password, is_legacy_hash, session_cookie, verify_password, AdminUser, AuthUser, DUMMY_HASH},
    error::{AppError, AppResult},
    fail,
    limits::{too_many, ClientIp, HOUR, MINUTE},
    model::{get_user, public_user, UserRow, USER_COLS},
    state::{now_ms, AppState},
};

async fn user_count(state: &AppState) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&state.db).await?)
}

pub async fn config(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let users = user_count(&state).await?;
    Ok(Json(json!({
        "registration": users == 0 || state.config.open_registration,
        "needsSetup": users == 0,
        "sso": super::sso::current(&state).await?.map(|o| json!({ "name": o.name })),
        "mail": crate::mail::current(&state).await?.is_some(),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewUser {
    #[serde(default)]
    username: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    password: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    email: Option<String>,
    /// Compte invité : fin de validité (ms).
    #[serde(default, rename = "expiresAt")]
    expires_at: Option<i64>,
    /// `"app"` : l'application (Tauri) veut le jeton dans la réponse, pas un cookie.
    #[serde(default)]
    client: Option<String>,
}

pub(super) fn check_password(p: &str) -> AppResult<()> {
    if p.chars().count() < 8 {
        fail!(bad_request, "Mot de passe trop court (8 caractères minimum)");
    }
    Ok(())
}

/// Crée un compte et l'ajoute au canal #general (créé au premier compte), sauf un invité.
async fn create_user(conn: &mut MySqlConnection, input: &NewUser, role: &str, password_hash: String) -> AppResult<i64> {
    let username = input.username.trim();
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_some() {
        fail!(conflict, "Cet identifiant est déjà pris");
    }
    let display = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(username)
        .chars()
        .take(64)
        .collect::<String>();
    let now = now_ms();
    let user_id = sqlx::query(
        "INSERT INTO users (username, display_name, password_hash, role, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(username)
    .bind(display)
    .bind(password_hash)
    .bind(role)
    .bind(now)
    .execute(&mut *conn)
    .await?
    .last_insert_id() as i64;

    let general: Option<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE type = 'public' AND name = 'general'")
        .fetch_optional(&mut *conn)
        .await?;
    match general {
        // Un invité n'entre que dans les canaux où on l'ajoute.
        Some(_) if role == "guest" => {}
        Some(room_id) => add_member(conn, room_id, user_id, "member").await?,
        None => {
            let room_id = sqlx::query(
                "INSERT INTO rooms (type, name, topic, created_by, created_at) VALUES ('public', 'general', 'Discussions générales', ?, ?)",
            )
            .bind(user_id)
            .bind(now)
            .execute(&mut *conn)
            .await?
            .last_insert_id() as i64;
            add_member(conn, room_id, user_id, "owner").await?;
        }
    }
    Ok(user_id)
}

/// Compte créé à la première connexion SSO (sans mot de passe utilisable).
pub(super) async fn create_sso_user(state: &AppState, username: &str, display_name: &str, email: Option<String>) -> AppResult<i64> {
    let first = user_count(state).await? == 0;
    let input = NewUser {
        username: username.to_string(),
        display_name: Some(display_name.to_string()),
        password: String::new(),
        role: None,
        email: None,
        client: None,
        expires_at: None,
    };
    let mut tx = state.db.begin().await?;
    // « ! » n'est jamais un hachage valide : la connexion par mot de passe est impossible.
    let id = create_user(&mut tx, &input, if first { "admin" } else { "user" }, "!sso".to_string()).await?;
    tx.commit().await?;
    if email.is_some() {
        set_email(state, id, email).await?;
    }
    let user = get_user(state, id).await?.ok_or_else(|| AppError::internal("compte introuvable"))?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": public_user(state, &user).await })).await;
    Ok(id)
}

/// Session ouverte après une connexion SSO (cookie pour le navigateur, jeton pour l'application).
/// Session ouverte par SSO. `sync` : ce que la connexion a donné côté équipes (voir `groups::SsoReport`).
pub(super) async fn sso_session(state: &AppState, user: &UserRow, app_client: bool, sync: Option<Value>) -> AppResult<Response> {
    session_response(state, user, app_client, StatusCode::OK, sync).await
}

fn validate_new_user(input: &NewUser) -> AppResult<()> {
    if !USERNAME_RE.is_match(input.username.trim()) {
        fail!(bad_request, "Identifiant invalide (2 à 32 caractères : lettres, chiffres, . _ -)");
    }
    check_password(&input.password)
}

/// Réponse de connexion : cookie pour le navigateur, jeton dans le corps pour l'application.
async fn session_response(state: &AppState, user: &UserRow, app_client: bool, status: StatusCode, sso_sync: Option<Value>) -> AppResult<Response> {
    let token = create_session(state, user.id).await?;
    let mut user_json = public_user(state, user).await;
    user_json["prefs"] = get_prefs(state, user.id).await?;
    let mut body = json!({ "user": user_json });
    if let Some(sync) = sso_sync {
        body["ssoSync"] = sync;
    }
    if app_client {
        body["token"] = json!(token);
        return Ok((status, Json(body)).into_response());
    }
    Ok((status, AppendHeaders([(SET_COOKIE, session_cookie(state, &token))]), Json(body)).into_response())
}

pub async fn register(State(state): State<AppState>, ClientIp(ip): ClientIp, body: Bytes) -> AppResult<Response> {
    let input: NewUser = parse(&body)?;
    let users = user_count(&state).await?;
    if users > 0 && !state.config.open_registration {
        fail!(forbidden, "Les inscriptions sont fermées");
    }
    state.limits.take(&format!("register:ip:{ip}"), 10, HOUR)?;
    validate_new_user(&input)?;
    let hash = hash_password(input.password.clone()).await?;
    // Premier compte = administrateur. Un verrou de la base garantit qu'il n'y en a qu'un,
    // même si deux inscriptions arrivent en même temps sur un serveur neuf.
    let mut conn = state.db.acquire().await?;
    let locked: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK('causerie-premier-compte', 10)").fetch_one(&mut *conn).await?;
    if locked != Some(1) {
        fail!(conflict, "Inscription en cours : réessayez");
    }
    let created = register_locked(&state, &mut conn, &input, hash).await;
    let _ = sqlx::query("DO RELEASE_LOCK('causerie-premier-compte')").execute(&mut *conn).await;
    drop(conn);
    let id = created?;

    let user = get_user(&state, id).await?.ok_or_else(|| AppError::internal("compte introuvable"))?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": public_user(&state, &user).await })).await;
    session_response(&state, &user, input.client.as_deref() == Some("app"), StatusCode::CREATED, None).await
}

/// Création du compte sous verrou : le rôle dépend du nombre de comptes à cet instant précis.
async fn register_locked(state: &AppState, conn: &mut MySqlConnection, input: &NewUser, hash: String) -> AppResult<i64> {
    use sqlx::Connection;
    let mut tx = conn.begin().await?;
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&mut *tx).await?;
    if before > 0 && !state.config.open_registration {
        fail!(forbidden, "Les inscriptions sont fermées");
    }
    let role = if before == 0 { "admin" } else { "user" };
    let id = create_user(&mut tx, input, role, hash).await?;
    tx.commit().await?;
    Ok(id)
}

#[derive(Deserialize)]
pub struct Login {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    client: Option<String>,
    /// Code de double authentification (6 chiffres) ou code de secours.
    #[serde(default)]
    code: Option<String>,
}

pub async fn login(State(state): State<AppState>, ClientIp(ip): ClientIp, body: Bytes) -> AppResult<Response> {
    let input: Login = parse(&body)?;
    // Freins contre la recherche de mot de passe : 10 échecs par compte et 30 par adresse en 15 minutes.
    let ip_key = format!("login:ip:{ip}");
    let user_key = format!("login:user:{}", input.username.trim().to_lowercase());
    if state.limits.blocked(&ip_key, 30, 15 * MINUTE) || state.limits.blocked(&user_key, 10, 15 * MINUTE) {
        return Err(too_many());
    }
    let row: Option<(i64, String)> = sqlx::query_as("SELECT id, password_hash FROM users WHERE username = ?")
        .bind(input.username.trim())
        .fetch_optional(&state.db)
        .await?;
    // Le hachage est toujours vérifié, pour ne pas révéler l'existence du compte par le temps de réponse.
    let hash = row.as_ref().map(|r| r.1.clone()).unwrap_or_else(|| DUMMY_HASH.clone());
    let valid = verify_password(input.password.clone(), hash.clone()).await;
    // Compte importé de Rocket.Chat : l'empreinte passe au format de Causerie.
    if let (Some((id, _)), true) = (&row, valid && is_legacy_hash(&hash)) {
        let new_hash = hash_password(input.password.clone()).await?;
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(new_hash).bind(id).execute(&state.db).await?;
    }
    let row_id = row.clone();
    let user = match (row, valid) {
        (Some((id, _)), true) => get_user(&state, id).await?,
        _ => None,
    };
    let Some(user) = user else {
        if let Some((id, _)) = &row_id {
            super::audit::log(&state, *id, "auth.login_failed", "", json!({ "ip": ip })).await;
        }
        state.limits.hit(&ip_key, 15 * MINUTE);
        state.limits.hit(&user_key, 15 * MINUTE);
        fail!(unauthorized, "Identifiant ou mot de passe incorrect")
    };
    if user.disabled {
        fail!(forbidden, "Ce compte est désactivé");
    }
    if user.expires_at.is_some_and(|e| e <= now_ms()) {
        fail!(forbidden, "Ce compte invité a expiré : demandez à un administrateur de le prolonger");
    }
    // Double authentification : sans code, on demande le code ; un mauvais code est refusé.
    if !super::twofactor::check_login(&state, user.id, input.code.as_deref()).await? {
        return Ok(Json(json!({ "twoFactor": true })).into_response());
    }
    state.limits.clear(&user_key);
    super::audit::log(&state, user.id, "auth.login", "", json!({ "ip": ip })).await;
    session_response(&state, &user, input.client.as_deref() == Some("app"), StatusCode::OK, None).await
}

pub async fn logout(State(state): State<AppState>, user: AuthUser) -> AppResult<Response> {
    // L'application retire son jeton push (DELETE /push/devices) avant de se déconnecter.
    sqlx::query("DELETE FROM sessions WHERE token = ?").bind(&user.token).execute(&state.db).await?;
    state.hub.disconnect_session(&user.token).await;
    Ok((AppendHeaders([(SET_COOKIE, clear_cookie())]), ok()).into_response())
}

async fn me_json(state: &AppState, id: i64) -> AppResult<Value> {
    let u = get_user(state, id).await?.ok_or_else(|| AppError::unauthorized("Non connecté"))?;
    Ok(public_user(state, &u).await)
}

/// Préférences personnelles (jamais envoyées aux autres utilisateurs).
pub async fn get_prefs(state: &AppState, user_id: i64) -> AppResult<Value> {
    let raw: String = sqlx::query_scalar("SELECT prefs FROM users WHERE id = ?").bind(user_id).fetch_one(&state.db).await?;
    let mut prefs: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let obj = prefs.as_object_mut().expect("objet");
    obj.entry("theme").or_insert(json!("system"));
    obj.entry("textSize").or_insert(json!("normal"));
    obj.entry("readReceipts").or_insert(json!(true));
    // Barre latérale : présentation, tri, regroupements.
    obj.entry("sidebarView").or_insert(json!("medium"));
    obj.entry("sidebarAvatars").or_insert(json!(true));
    obj.entry("sidebarSort").or_insert(json!("activity"));
    obj.entry("groupUnread").or_insert(json!(false));
    obj.entry("groupFavorites").or_insert(json!(true));
    obj.entry("groupTypes").or_insert(json!(true));
    Ok(prefs)
}

/// L'utilisateur connecté, avec ses préférences.
async fn me_private(state: &AppState, id: i64) -> AppResult<Value> {
    let mut me = me_json(state, id).await?;
    me["prefs"] = get_prefs(state, id).await?;
    me["email"] = json!(get_user(state, id).await?.and_then(|u| u.email));
    let (verified, minutes): (bool, i32) =
        sqlx::query_as("SELECT email_verified, email_notify_minutes FROM users WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    me["emailVerified"] = json!(verified);
    me["emailNotifyMinutes"] = json!(minutes);
    me["mailEnabled"] = json!(crate::mail::current(state).await?.is_some());
    // Compte créé par SSO : pas de mot de passe à changer.
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    me["hasPassword"] = json!(hash.starts_with('$'));
    me["ssoName"] = json!(super::sso::current(state).await?.map(|o| o.name));
    let role = me["role"].as_str().unwrap_or("user").to_string();
    me["permissions"] = json!(super::roles::of_role(&role));
    Ok(me)
}

pub async fn me(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    Ok(Json(json!({ "user": me_private(&state, user.id).await? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMe {
    display_name: Option<String>,
    current_password: Option<String>,
    new_password: Option<String>,
    status: Option<String>,
    status_text: Option<String>,
    status_emoji: Option<String>,
    /// Fin du statut personnalisé ; 0 ou absent avec statusText : sans fin.
    status_until: Option<i64>,
    job_title: Option<String>,
    bio: Option<String>,
    prefs: Option<PrefsInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefsInput {
    theme: Option<String>,
    text_size: Option<String>,
    read_receipts: Option<bool>,
    sidebar_view: Option<String>,
    sidebar_avatars: Option<bool>,
    sidebar_sort: Option<String>,
    group_unread: Option<bool>,
    group_favorites: Option<bool>,
    group_types: Option<bool>,
}

pub async fn update_me(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateMe = parse(&body)?;
    if let Some(name) = &input.display_name {
        let name = trimmed(name, 64, "Nom affiché")?;
        if name.is_empty() {
            fail!(bad_request, "Nom affiché vide");
        }
        sqlx::query("UPDATE users SET display_name = ? WHERE id = ?").bind(name).bind(user.id).execute(&state.db).await?;
    }
    if let Some(status) = &input.status {
        if !matches!(status.as_str(), "auto" | "away" | "busy") {
            fail!(bad_request, "Statut inconnu");
        }
        sqlx::query("UPDATE users SET status = ? WHERE id = ?").bind(status).bind(user.id).execute(&state.db).await?;
    }
    if let Some(text) = &input.status_text {
        let text = trimmed(text, 100, "Message de statut")?;
        let emoji = trimmed(input.status_emoji.as_deref().unwrap_or(""), 64, "Emoji du statut")?;
        let until = input.status_until.filter(|t| *t > 0 && !text.is_empty());
        if until.is_some_and(|t| t <= crate::state::now_ms()) {
            fail!(bad_request, "La fin du statut est déjà passée");
        }
        sqlx::query("UPDATE users SET status_text = ?, status_emoji = ?, status_until = ? WHERE id = ?")
            .bind(&text)
            .bind(if text.is_empty() { "" } else { emoji.as_str() })
            .bind(until)
            .bind(user.id)
            .execute(&state.db)
            .await?;
    }
    if let Some(t) = &input.job_title {
        let t = trimmed(t, 100, "Fonction")?;
        sqlx::query("UPDATE users SET job_title = ? WHERE id = ?").bind(t).bind(user.id).execute(&state.db).await?;
    }
    if let Some(b) = &input.bio {
        let b = trimmed(b, 500, "Présentation")?;
        sqlx::query("UPDATE users SET bio = ? WHERE id = ?").bind(b).bind(user.id).execute(&state.db).await?;
    }
    if let Some(p) = &input.prefs {
        let mut prefs = get_prefs(&state, user.id).await?;
        if let Some(t) = &p.theme {
            if !matches!(t.as_str(), "system" | "light" | "dark") {
                fail!(bad_request, "Thème inconnu");
            }
            prefs["theme"] = json!(t);
        }
        if let Some(t) = &p.text_size {
            if !matches!(t.as_str(), "small" | "normal" | "large" | "xlarge") {
                fail!(bad_request, "Taille de texte inconnue");
            }
            prefs["textSize"] = json!(t);
        }
        if let Some(r) = p.read_receipts {
            prefs["readReceipts"] = json!(r);
        }
        if let Some(v) = &p.sidebar_view {
            if !matches!(v.as_str(), "extended" | "medium" | "condensed") {
                fail!(bad_request, "Présentation inconnue");
            }
            prefs["sidebarView"] = json!(v);
        }
        if let Some(v) = &p.sidebar_sort {
            if !matches!(v.as_str(), "activity" | "name") {
                fail!(bad_request, "Tri inconnu");
            }
            prefs["sidebarSort"] = json!(v);
        }
        for (key, value) in [
            ("sidebarAvatars", p.sidebar_avatars),
            ("groupUnread", p.group_unread),
            ("groupFavorites", p.group_favorites),
            ("groupTypes", p.group_types),
        ] {
            if let Some(v) = value {
                prefs[key] = json!(v);
            }
        }
        sqlx::query("UPDATE users SET prefs = ? WHERE id = ?").bind(prefs.to_string()).bind(user.id).execute(&state.db).await?;
        // Les autres fenêtres de la même personne suivent.
        state.hub.send_to_user(user.id, &json!({ "type": "prefs.updated", "prefs": prefs })).await;
        if p.read_receipts.is_some() {
            crate::routes::rooms::push_receipts_for_user(&state, user.id).await;
        }
    }
    if let Some(new_password) = input.new_password {
        let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
            .bind(user.id)
            .fetch_one(&state.db)
            .await?;
        if !verify_password(input.current_password.unwrap_or_default(), hash).await {
            fail!(forbidden, "Mot de passe actuel incorrect");
        }
        check_password(&new_password)?;
        let hash = hash_password(new_password).await?;
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(hash).bind(user.id).execute(&state.db).await?;
        // Les autres sessions, leurs connexions ouvertes et les assistants IA autorisés sont retirés.
        crate::auth::revoke_access(&state, user.id, Some(&user.token)).await?;
        super::audit::log(&state, user.id, "auth.password_changed", "", json!({})).await;
    }
    let me = me_json(&state, user.id).await?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": me })).await;
    Ok(Json(json!({ "user": me_private(&state, user.id).await? })))
}

pub async fn list_users(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    // Un invité ne voit que les personnes avec qui il partage un salon.
    let rows: Vec<UserRow> = if user.is_guest() {
        sqlx::query_as(&format!(
            "SELECT {USER_COLS} FROM users WHERE disabled = FALSE AND (id = ? OR id IN (
               SELECT b.user_id FROM room_members a JOIN room_members b ON b.room_id = a.room_id WHERE a.user_id = ?))
             ORDER BY display_name"
        ))
        .bind(user.id)
        .bind(user.id)
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE disabled = FALSE ORDER BY display_name"))
            .fetch_all(&state.db)
            .await?
    };
    let mut users = Vec::with_capacity(rows.len());
    for u in &rows {
        users.push(public_user(&state, u).await);
    }
    Ok(Json(json!({ "users": users })))
}

async fn admin_json(state: &AppState, u: &UserRow) -> Value {
    let mut v = public_user(state, u).await;
    v["disabled"] = json!(u.disabled);
    v["createdAt"] = json!(u.created_at);
    v["email"] = json!(u.email);
    v["expiresAt"] = json!(u.expires_at);
    v
}

/// Date de fin d'un compte invité : dans le futur, à 10 ans au plus.
fn check_expiry(at: Option<i64>) -> AppResult<Option<i64>> {
    if let Some(e) = at {
        let now = now_ms();
        if e <= now || e > now + 3650 * 86_400_000 {
            fail!(bad_request, "Date de fin invalide");
        }
    }
    Ok(at)
}

/// Adresse email normalisée (vide : aucune).
pub(super) fn clean_email(email: &str) -> AppResult<Option<String>> {
    let e = email.trim().to_lowercase();
    if e.is_empty() {
        return Ok(None);
    }
    if e.len() > 255 || !e.contains('@') || e.starts_with('@') || e.ends_with('@') || e.contains(char::is_whitespace) {
        fail!(bad_request, "Adresse email invalide");
    }
    Ok(Some(e))
}

async fn set_email(state: &AppState, id: i64, email: Option<String>) -> AppResult<()> {
    if let Some(e) = &email {
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ? AND id <> ?")
            .bind(e)
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
        if taken.is_some() {
            fail!(conflict, "Cette adresse email est déjà utilisée par un autre compte");
        }
    }
    sqlx::query("UPDATE users SET email = ?, email_verified = TRUE WHERE id = ?").bind(email).bind(id).execute(&state.db).await?;
    Ok(())
}

/// Compte créé avec une invitation : mot de passe choisi par la personne, adresse email
/// déclarée (non vérifiée), canaux de l'invitation rejoints. Ouvre la session.
pub(super) async fn create_invited_user(
    state: &AppState,
    invite_id: i64,
    username: &str,
    display_name: &str,
    password: &str,
    email: Option<String>,
    email_verified: bool,
    room_ids: &[i64],
    app_client: bool,
) -> AppResult<(i64, Response)> {
    let input = NewUser {
        username: username.to_string(),
        display_name: Some(display_name.to_string()),
        password: password.to_string(),
        role: None,
        email: None,
        client: None,
        expires_at: None,
    };
    validate_new_user(&input)?;
    if let Some(e) = &email {
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ?").bind(e).fetch_optional(&state.db).await?;
        if taken.is_some() {
            fail!(conflict, "Cette adresse email est déjà utilisée par un autre compte");
        }
    }
    let hash = hash_password(input.password.clone()).await?;
    let mut tx = state.db.begin().await?;
    // L'invitation est relue et verrouillée : deux inscriptions simultanées ne dépassent pas la limite.
    let row: Option<(Option<i32>, i32, Option<i64>, bool, bool, Option<i32>)> =
        sqlx::query_as("SELECT max_uses, uses, expires_at, revoked, guest, guest_days FROM invites WHERE id = ? FOR UPDATE")
            .bind(invite_id)
            .fetch_optional(&mut *tx)
            .await?;
    let (guest, guest_days) = match row {
        Some((max, uses, exp, revoked, guest, days))
            if !revoked && max.is_none_or(|m| uses < m) && exp.is_none_or(|e| e > now_ms()) => (guest, days),
        _ => fail!(gone, "Cette invitation n'est plus valable"),
    };
    let id = create_user(&mut tx, &input, if guest { "guest" } else { "user" }, hash).await?;
    if guest {
        if let Some(days) = guest_days {
            sqlx::query("UPDATE users SET expires_at = ? WHERE id = ?")
                .bind(now_ms() + i64::from(days) * 86_400_000)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    sqlx::query("UPDATE users SET invite_id = ?, email = ?, email_verified = ?, email_notified_id = (SELECT COALESCE(MAX(id), 0) FROM messages) WHERE id = ?")
        .bind(invite_id)
        .bind(&email)
        .bind(email_verified)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE invites SET uses = uses + 1 WHERE id = ?").bind(invite_id).execute(&mut *tx).await?;
    for rid in room_ids {
        let ok_room: Option<i64> = sqlx::query_scalar("SELECT id FROM rooms WHERE id = ? AND type <> 'dm'")
            .bind(rid)
            .fetch_optional(&mut *tx)
            .await?;
        if ok_room.is_some() {
            add_member(&mut tx, *rid, id, "member").await?;
        }
    }
    tx.commit().await?;
    let user = get_user(state, id).await?.ok_or_else(|| AppError::internal("compte introuvable"))?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": public_user(state, &user).await })).await;
    Ok((id, session_response(state, &user, app_client, StatusCode::CREATED, None).await?))
}

pub async fn admin_list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let rows: Vec<UserRow> = sqlx::query_as(&format!("SELECT {USER_COLS} FROM users ORDER BY username"))
        .fetch_all(&state.db)
        .await?;
    let two_factor = super::twofactor::enabled_ids(&state).await?;
    let mut users = Vec::with_capacity(rows.len());
    for u in &rows {
        let mut v = admin_json(&state, u).await;
        v["twoFactor"] = json!(two_factor.contains(&u.id));
        users.push(v);
    }
    Ok(Json(json!({ "users": users })))
}

pub async fn admin_create(State(state): State<AppState>, _admin: AdminUser, body: Bytes) -> AppResult<Response> {
    let input: NewUser = parse(&body)?;
    validate_new_user(&input)?;
    let role = match input.role.as_deref() {
        Some(r) if super::roles::exists(r) => r,
        _ => "user",
    };
    let expires = if role == "guest" { check_expiry(input.expires_at)? } else { None };
    let hash = hash_password(input.password.clone()).await?;
    let mut tx = state.db.begin().await?;
    let email = clean_email(input.email.as_deref().unwrap_or(""))?;
    let id = create_user(&mut tx, &input, role, hash).await?;
    sqlx::query("UPDATE users SET expires_at = ? WHERE id = ?").bind(expires).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    if email.is_some() {
        set_email(&state, id, email).await?;
    }
    let user = get_user(&state, id).await?.ok_or_else(|| AppError::internal("compte introuvable"))?;
    let public = public_user(&state, &user).await;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": public })).await;
    Ok((StatusCode::CREATED, Json(json!({ "user": public }))).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUpdate {
    /// Fin de validité d'un compte invité (ms) ; avec `noExpiry`, sans fin.
    expires_at: Option<i64>,
    #[serde(default)]
    no_expiry: bool,
    role: Option<String>,
    disabled: Option<bool>,
    password: Option<String>,
    email: Option<String>,
}

pub async fn admin_update(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let input: AdminUpdate = parse(&body)?;
    let Some(target) = get_user(&state, id).await? else { fail!(not_found, "Utilisateur introuvable") };

    let active_admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = FALSE")
        .fetch_one(&state.db)
        .await?;
    let loses_admin = target.role == "admin"
        && !target.disabled
        && (input.role.as_deref().is_some_and(|r| r != "admin") || input.disabled == Some(true));
    if loses_admin && active_admins <= 1 {
        fail!(bad_request, "Il doit rester au moins un administrateur actif");
    }

    let mut kick = false;
    if let Some(role) = input.role.as_deref().filter(|r| super::roles::exists(r)) {
        sqlx::query("UPDATE users SET role = ? WHERE id = ?").bind(role).bind(id).execute(&state.db).await?;
        if role != "guest" {
            sqlx::query("UPDATE users SET expires_at = NULL WHERE id = ?").bind(id).execute(&state.db).await?;
        }
        // Devenu invité : ses fenêtres ouvertes rechargent leurs droits.
        // Rôle changé : ses fenêtres ouvertes rechargent leurs droits.
        kick |= role != target.role;
    }
    if input.no_expiry || input.expires_at.is_some() {
        let at = if input.no_expiry { None } else { check_expiry(input.expires_at)? };
        sqlx::query("UPDATE users SET expires_at = ? WHERE id = ? AND role = 'guest'").bind(at).bind(id).execute(&state.db).await?;
    }
    if let Some(email) = &input.email {
        set_email(&state, id, clean_email(email)?).await?;
    }
    if let Some(disabled) = input.disabled {
        sqlx::query("UPDATE users SET disabled = ? WHERE id = ?").bind(disabled).bind(id).execute(&state.db).await?;
        kick |= disabled;
    }
    if let Some(password) = input.password {
        check_password(&password)?;
        let hash = hash_password(password).await?;
        sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(hash).bind(id).execute(&state.db).await?;
        kick = true;
    }
    if kick {
        crate::auth::revoke_access(&state, id, None).await?;
        sqlx::query("DELETE FROM push_devices WHERE user_id = ?").bind(id).execute(&state.db).await?;
    }
    let user = get_user(&state, id).await?.ok_or_else(|| AppError::internal("compte introuvable"))?;
    state.hub.broadcast(&json!({ "type": "user.updated", "user": public_user(&state, &user).await })).await;
    Ok(Json(json!({ "user": admin_json(&state, &user).await })))
}

#[derive(Deserialize)]
pub struct Device {
    platform: String,
    token: String,
}

/// L'application mobile enregistre son jeton push (APNs ou FCM).
pub async fn register_device(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: Device = parse(&body)?;
    if input.platform != "apns" && input.platform != "fcm" {
        fail!(bad_request, "Plateforme inconnue");
    }
    if input.token.is_empty() || input.token.len() > 255 || !input.token.is_ascii() {
        fail!(bad_request, "Jeton invalide");
    }
    let now = now_ms();
    // Un appareil change parfois de propriétaire : le jeton est réattribué.
    sqlx::query(
        "INSERT INTO push_devices (user_id, platform, token, created_at, last_seen) VALUES (?, ?, ?, ?, ?)
         ON DUPLICATE KEY UPDATE user_id = VALUES(user_id), last_seen = VALUES(last_seen)",
    )
    .bind(user.id)
    .bind(&input.platform)
    .bind(&input.token)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await?;
    Ok(ok())
}

pub async fn unregister_device(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: Device = parse(&body)?;
    sqlx::query("DELETE FROM push_devices WHERE user_id = ? AND platform = ? AND token = ?")
        .bind(user.id)
        .bind(&input.platform)
        .bind(&input.token)
        .execute(&state.db)
        .await?;
    Ok(ok())
}

/// Statuts personnalisés arrivés à leur fin : effacés, et les autres en sont prévenus.
pub async fn expire_statuses(state: &AppState) {
    let now = now_ms();
    let ids: Vec<i64> = match sqlx::query_scalar("SELECT id FROM users WHERE status_until IS NOT NULL AND status_until <= ?")
        .bind(now)
        .fetch_all(&state.db)
        .await
    {
        Ok(ids) => ids,
        Err(e) => return tracing::warn!("fin des statuts : {e}"),
    };
    for id in ids {
        let _ = sqlx::query("UPDATE users SET status_text = '', status_emoji = '', status_until = NULL WHERE id = ?").bind(id).execute(&state.db).await;
        if let Ok(Some(u)) = get_user(state, id).await {
            state.hub.broadcast(&json!({ "type": "user.updated", "user": public_user(state, &u).await })).await;
        }
    }
}
