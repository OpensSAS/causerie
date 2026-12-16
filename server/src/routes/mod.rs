pub mod account;
pub mod avatars;
mod branding;
mod discussions;
mod emojis;
mod twofactor;
mod calls;
pub mod roles;
pub mod retention;
pub mod audit;
pub mod groups;
mod teams;
pub mod files;
mod gifs;
mod drafts;
mod backup;
mod bots;
mod commands;
pub mod emails;
mod mailtpl;
mod invites;
pub mod polls;
mod publish;
mod imports;
mod rcimport;
pub mod scheduled;
mod sso;
pub mod ssosync;
pub mod oauth;
pub mod mcp;
mod webhooks;
mod marks;
pub mod previews;
pub mod messages;
pub mod rooms;
pub mod threads;

use std::sync::LazyLock;

use axum::{
    body::Bytes,
    extract::DefaultBodyLimit,
    middleware,
    routing::{delete, get, patch, post, put},
    Router,
};
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sqlx::MySqlConnection;

use crate::{
    auth::{check_origin, AuthUser},
    error::{AppError, AppResult},
    model::{get_member, get_room, room_for_user, MemberRow, RoomRow},
    realtime::room_member_ids,
    state::{now_ms, AppState},
};

pub fn router(state: AppState) -> Router<AppState> {
    let upload_limit = (state.config.max_upload_bytes as usize).saturating_mul(10).saturating_add(1024 * 1024);
    Router::new()
        .route("/config", get(account::config))
        .route("/auth/register", post(account::register))
        .route("/auth/login", post(account::login))
        .route("/auth/logout", post(account::logout))
        .route("/auth/sso/start", get(sso::start))
        .route("/auth/sso/callback", get(sso::callback))
        .route("/auth/sso/exchange", post(sso::exchange))
        .route("/oauth/request", get(oauth::request_info))
        .route("/oauth/decide", post(oauth::decide))
        .route("/oauth/grants", get(oauth::grants))
        .route("/oauth/grants/{client_id}", delete(oauth::revoke_grant))
        .route("/me", get(account::me).patch(account::update_me))
        .route("/me/avatar", post(avatars::upload).delete(avatars::remove).layer(DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/avatars/{name}", get(avatars::get))
        .route("/branding", get(branding::get))
        .route("/branding/home", get(branding::home))
        .route("/branding/files/{name}", get(branding::file))
        .route("/admin/branding", get(branding::admin_get).put(branding::update))
        .route(
            "/admin/branding/{slot}",
            post(branding::upload).delete(branding::remove).layer(DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route("/users", get(account::list_users))
        .route("/admin/users", get(account::admin_list).post(account::admin_create))
        .route("/admin/users/{id}", patch(account::admin_update))
        .route("/admin/sso", get(sso::admin_get).put(sso::admin_save))
        .route("/admin/invites", get(invites::list).post(invites::create))
        .route("/admin/backups", get(backup::list).post(backup::create))
        .route("/admin/backups/upload", post(backup::upload).layer(DefaultBodyLimit::disable()))
        .route("/admin/backups/{name}", delete(backup::remove))
        .route("/admin/backups/{name}/link", get(backup::link))
        .route("/admin/backups/{name}/restore", post(backup::restore))
        .route("/admin/wipe", post(backup::wipe))
        .route("/admin/exports", post(backup::export))
        .route("/admin/import/rocketchat", get(rcimport::status).post(rcimport::upload).layer(DefaultBodyLimit::disable()))
        .route("/admin/import/autres", get(imports::status))
        .route("/admin/import/{source}", post(imports::upload).layer(DefaultBodyLimit::disable()))
        .route("/downloads/{kind}/{name}", get(backup::download))
        .route("/admin/bots", get(bots::list).post(bots::create))
        .route("/admin/bots/{id}", patch(bots::update))
        .route("/admin/bots/{id}/token", post(bots::new_token_route))
        .route("/admin/commands", get(commands::admin_list).post(commands::create))
        .route("/admin/commands/{id}", patch(commands::update).delete(commands::remove))
        .route("/commands", get(commands::list))
        .route("/commands/run", post(commands::run))
        .route("/admin/invites/{id}", patch(invites::update).delete(invites::remove))
        .route("/invites/{token}", get(invites::info))
        .route("/invites/{token}/accept", post(invites::accept))
        .route("/admin/sso/test", post(sso::admin_test))
        .route("/admin/sso/sync", get(ssosync::admin_get).put(ssosync::admin_save).post(ssosync::admin_run))
        .route("/admin/mail", get(emails::admin_get).put(emails::admin_save))
        .route("/admin/mail/test", post(emails::admin_test))
        .route("/admin/mail/templates", get(mailtpl::list))
        .route("/admin/mail/templates/{kind}", put(mailtpl::save).delete(mailtpl::reset))
        .route("/admin/mail/templates/{kind}/preview", post(mailtpl::preview))
        .route("/admin/mail/templates/{kind}/test", post(mailtpl::test))
        .route("/me/email", put(emails::set_own))
        .route("/me/email/verify", post(emails::resend))
        .route("/me/email-notifications", put(emails::set_notify))
        .route("/auth/email/verify", post(emails::verify))
        .route("/auth/password/forgot", post(emails::forgot))
        .route("/auth/password/reset", post(emails::reset))
        .route("/admin/webhooks", get(webhooks::list).post(webhooks::create))
        .route("/admin/webhooks/{id}", patch(webhooks::update).delete(webhooks::remove))
        .route("/admin/webhooks/{id}/test", post(webhooks::test))
        .route("/hooks/{token}", post(webhooks::incoming))
        .route("/push/devices", post(account::register_device).delete(account::unregister_device))
        .route("/rooms", get(rooms::list).post(rooms::create))
        .route("/rooms/browse", get(rooms::browse))
        .route("/rooms/dm", post(rooms::open_dm))
        .route("/rooms/{id}", patch(rooms::update).delete(rooms::remove))
        .route("/rooms/{id}/join", post(rooms::join))
        .route("/rooms/{id}/leave", post(rooms::leave))
        .route("/rooms/{id}/members", get(rooms::members).post(rooms::add_member_route))
        .route("/rooms/{id}/members/{user_id}", delete(rooms::remove_member))
        .route("/rooms/{id}/read", post(rooms::mark_read))
        .route("/rooms/{id}/unread", post(rooms::mark_unread))
        .route("/rooms/{id}/notify", post(rooms::set_notify))
        .route("/rooms/{id}/favorite", post(rooms::set_favorite))
        .route("/emojis", get(emojis::list))
        .route("/emojis/files/{file}", get(emojis::file))
        .route("/admin/emojis", post(emojis::create))
        .route("/admin/emojis/{id}", delete(emojis::remove))
        .route("/admin/audit", get(audit::list))
        .route("/roles", get(roles::public_list))
        .route("/gifs/config", get(gifs::config))
        .route("/admin/gifs", get(gifs::admin_get).put(gifs::admin_save))
        .route("/calls/config", get(calls::config))
        .route("/admin/calls", get(calls::admin_get).put(calls::admin_save))
        .route("/rooms/{id}/call", post(calls::start))
        .route("/messages/{id}/call/join", post(calls::join))
        .route("/admin/roles", get(roles::admin_list).post(roles::create))
        .route("/admin/roles/{name}", patch(roles::update).delete(roles::remove))
        .route("/admin/retention", get(retention::get_settings).put(retention::save_settings))
        .route("/admin/retention/run", post(retention::run_now))
        .route("/me/2fa", get(twofactor::status))
        .route("/me/2fa/setup", post(twofactor::setup))
        .route("/me/2fa/enable", post(twofactor::enable))
        .route("/me/2fa/disable", post(twofactor::disable))
        .route("/me/2fa/recovery", post(twofactor::new_recovery))
        .route("/admin/users/{id}/2fa", delete(twofactor::admin_reset))
        .route("/rooms/{id}/discussions", get(discussions::list).post(discussions::create))
        .route("/teams", get(teams::list))
        .route("/teams/{id}", get(teams::detail))
        .route("/rooms/{id}/teams", get(teams::of_room).post(teams::invite))
        .route("/rooms/{id}/teams/{team_id}", delete(teams::uninvite))
        .route("/admin/groups", get(groups::list).post(groups::create))
        .route("/admin/rooms", get(groups::all_rooms))
        .route("/admin/groups-settings", put(groups::settings))
        .route("/admin/groups/{id}", patch(groups::update).delete(groups::remove))
        .route("/admin/groups/{id}/members", get(groups::members).post(groups::add_members))
        .route("/admin/groups/{id}/members/{user_id}", delete(groups::remove_member))
        .route("/rooms/{id}/messages", get(messages::list).post(messages::create))
        .route("/messages/{id}", get(marks::get).patch(messages::edit).delete(messages::remove))
        .route("/messages/{id}/pin", post(marks::pin).delete(marks::unpin))
        .route("/messages/{id}/save", post(marks::save).delete(marks::unsave))
        .route("/rooms/{id}/pinned", get(marks::pinned))
        .route("/rooms/{id}/files", get(files::room_files))
        .route("/rooms/{id}/receipts", get(rooms::receipts))
        .route("/messages/{id}/history", get(messages::history))
        .route("/drafts", get(drafts::list).put(drafts::save))
        .route("/scheduled", get(scheduled::list).post(scheduled::create))
        .route("/scheduled/{id}", patch(scheduled::update).delete(scheduled::remove))
        .route("/scheduled/{id}/send", post(scheduled::send_now))
        .route("/messages/{id}/reminder", put(scheduled::set_reminder).delete(scheduled::remove_reminder))
        .route("/rooms/{id}/polls", post(polls::create))
        .route("/messages/{id}/vote", get(polls::mine).post(polls::vote))
        .route("/messages/{id}/poll", post(polls::close))
        .route("/rooms/{id}/members/{user_id}/role", post(rooms::set_role))
        .route("/saved", get(marks::saved))
        .route("/previews", get(previews::get))
        .route("/previews/{hash}/image", get(previews::image))
        .route("/messages/{id}/thread", get(messages::thread))
        .route("/messages/{id}/reactions", post(messages::react))
        .route("/threads", get(threads::list))
        .route("/threads/{id}/follow", post(threads::follow).delete(threads::unfollow))
        .route("/threads/{id}/read", post(threads::read))
        .route("/search", get(messages::search))
        .route("/uploads", post(files::upload).layer(DefaultBodyLimit::max(upload_limit)))
        .route("/files/{id}/{name}", get(files::download))
        .fallback(|| async { AppError::not_found("Route inconnue") })
        .layer(DefaultBodyLimit::max(256 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), audit_admin))
        .layer(middleware::from_fn_with_state(state, check_origin))
}

/// Journal d'audit : toute modification sous /admin est consignée (méthode, chemin, auteur),
/// avec le nom des champs envoyés et, en cas d'échec, le code de refus.
/// Les valeurs ne sont jamais enregistrées : elles peuvent contenir des mots de passe ou des secrets.
async fn audit_admin(
    axum::extract::State(state): axum::extract::State<AppState>,
    req: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let watched = method != axum::http::Method::GET && path.starts_with("/admin/") && !path.starts_with("/admin/audit");
    let token = if watched {
        crate::auth::bearer_token(req.headers()).or_else(|| crate::auth::cookie_token(req.headers()))
    } else {
        None
    };
    // Petits corps JSON seulement : on en retient le nom des champs (« role », « disabled »…).
    let small_json = watched
        && req.headers().get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|c| c.starts_with("application/json"))
        && req.headers().get(axum::http::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| n <= 64 * 1024);
    let mut fields: Vec<String> = Vec::new();
    let req = if small_json {
        let (parts, body) = req.into_parts();
        let bytes = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            fields = map.keys().take(30).cloned().collect();
        }
        axum::extract::Request::from_parts(parts, axum::body::Body::from(bytes))
    } else {
        req
    };
    let res = next.run(req).await;
    let status = res.status();
    if watched && (status.is_success() || status.is_client_error()) {
        let user = match token {
            Some(t) => crate::auth::user_from_token(&state, &t).await.ok().flatten(),
            None => None,
        };
        if let Some(user) = user {
            let action = format!("{} {}", method, path.trim_start_matches("/admin/"));
            let mut details = json!({});
            if !fields.is_empty() {
                details["champs"] = json!(fields);
            }
            if !status.is_success() {
                details["refus"] = json!(status.as_u16());
            }
            audit::log(&state, user.id, &action, "", details).await;
        }
    }
    res
}

/* ---------------------------------------------------------------- */
/* Outils communs aux routes                                         */
/* ---------------------------------------------------------------- */

/// Lit un corps JSON (un corps vide vaut `{}`) en renvoyant une erreur JSON lisible.
pub fn parse<T: DeserializeOwned>(body: &Bytes) -> AppResult<T> {
    let data: &[u8] = if body.iter().all(|b| b.is_ascii_whitespace()) { b"{}" } else { body };
    serde_json::from_slice(data).map_err(|e| AppError::bad_request(format!("Requête invalide : {e}")))
}

pub static USERNAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._-]{2,32}$").unwrap());
pub static ROOM_NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}._-]{1,40}$").unwrap());

pub fn trimmed(value: &str, max_chars: usize, field: &str) -> AppResult<String> {
    let v = value.trim();
    if v.chars().count() > max_chars {
        return Err(AppError::bad_request(format!("{field} trop long")));
    }
    Ok(v.to_string())
}

/// Le salon existe et l'utilisateur en est membre.
pub async fn require_member(state: &AppState, room_id: i64, user_id: i64) -> AppResult<(RoomRow, MemberRow)> {
    let room = get_room(state, room_id).await?.ok_or_else(|| AppError::not_found("Salon introuvable"))?;
    let member = get_member(state, room_id, user_id)
        .await?
        .ok_or_else(|| AppError::forbidden("Vous n'êtes pas membre de ce salon"))?;
    Ok((room, member))
}

/// Modérer : épingler, supprimer les messages des autres, retirer des membres, changer le sujet.
pub fn can_moderate(user: &AuthUser, room: &RoomRow, member: &MemberRow) -> bool {
    user.is_admin() || (room.kind != "dm" && (member.role == "owner" || member.role == "moderator"))
}

/// Gérer : renommer, supprimer, archiver, passer en annonces, nommer les modérateurs.
pub fn can_manage(user: &AuthUser, room: &RoomRow, member: &MemberRow) -> bool {
    user.is_admin() || (room.kind != "dm" && member.role == "owner")
}

/// Peut-on publier ici ? Archivé : personne. Annonces : messages principaux réservés aux modérateurs.
pub fn check_can_post(user: &AuthUser, room: &RoomRow, member: &MemberRow, in_thread: bool) -> AppResult<()> {
    if room.archived {
        return Err(AppError::forbidden("Ce canal est archivé : on ne peut plus y écrire"));
    }
    if room.read_only && !in_thread && !can_moderate(user, room, member) {
        return Err(AppError::forbidden("Canal d'annonces : seuls les modérateurs y publient. Vous pouvez répondre dans un fil."));
    }
    Ok(())
}

/// Envoie à chaque membre indiqué (tous par défaut) l'état à jour du salon.
pub async fn push_room_state(state: &AppState, room_id: i64, user_ids: Option<Vec<i64>>) {
    let ids = match user_ids {
        Some(ids) => ids,
        None => room_member_ids(state, room_id).await,
    };
    for uid in ids {
        if let Ok(Some(view)) = room_for_user(state, room_id, uid).await {
            state.hub.send_to_user(uid, &json!({ "type": "room.updated", "room": view })).await;
        }
    }
}

/// Ajoute un membre ; il ne voit pas tout l'historique comme « non lu ».
pub async fn add_member(conn: &mut MySqlConnection, room_id: i64, user_id: i64, role: &str) -> AppResult<()> {
    let last: i64 = sqlx::query_scalar("SELECT CAST(COALESCE(MAX(id), 0) AS SIGNED) FROM messages WHERE room_id = ?")
        .bind(room_id)
        .fetch_one(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT IGNORE INTO room_members (room_id, user_id, role, last_read_id, joined_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(room_id)
    .bind(user_id)
    .bind(role)
    .bind(last)
    .bind(now_ms())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub fn ok() -> axum::Json<Value> {
    axum::Json(json!({ "ok": true }))
}
