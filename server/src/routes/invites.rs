//! Invitations par lien : l'administrateur crée un lien ; la personne qui l'ouvre choisit
//! son identifiant et son mot de passe. Le lien peut être limité (nombre d'utilisations,
//! date d'expiration, domaines d'adresse email) et fait rejoindre des canaux choisis.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    account::{clean_email, create_invited_user},
    ok, parse, trimmed,
};
use crate::{
    auth::{new_token, AdminUser},
    config::parse_domains,
    error::{AppError, AppResult},
    fail,
    state::{now_ms, AppState},
};

#[derive(sqlx::FromRow)]
struct InviteRow {
    id: i64,
    token: String,
    note: String,
    email_domains: String,
    room_ids: String,
    max_uses: Option<i32>,
    uses: i32,
    expires_at: Option<i64>,
    revoked: bool,
    created_at: i64,
    email: Option<String>,
    guest: bool,
    guest_days: Option<i32>,
}

const INVITE_COLS: &str =
    "id, CAST(token AS CHAR) AS token, note, email_domains, room_ids, max_uses, uses, expires_at, revoked, created_at, email, guest, guest_days";

impl InviteRow {
    fn rooms(&self) -> Vec<i64> {
        serde_json::from_str(&self.room_ids).unwrap_or_default()
    }
    fn domains(&self) -> Vec<String> {
        parse_domains(&self.email_domains)
    }
    /// Raison pour laquelle le lien ne marche plus (None : valable).
    fn problem(&self) -> Option<&'static str> {
        if self.revoked {
            Some("Cette invitation a été retirée")
        } else if self.expires_at.is_some_and(|e| e <= now_ms()) {
            Some("Cette invitation a expiré")
        } else if self.max_uses.is_some_and(|m| self.uses >= m) {
            Some("Cette invitation a déjà servi le nombre de fois prévu")
        } else {
            None
        }
    }
}

async fn admin_json(state: &AppState, r: &InviteRow) -> AppResult<Value> {
    let mut rooms = Vec::new();
    for id in r.rooms() {
        let name: Option<Option<String>> =
            sqlx::query_scalar("SELECT name FROM rooms WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
        if let Some(Some(n)) = name {
            rooms.push(json!({ "id": id, "name": n }));
        }
    }
    Ok(json!({
        "id": r.id,
        "path": format!("/?invite={}", r.token),
        "note": r.note,
        "emailDomains": r.domains(),
        "rooms": rooms,
        "maxUses": r.max_uses,
        "uses": r.uses,
        "expiresAt": r.expires_at,
        "revoked": r.revoked,
        "createdAt": r.created_at,
        "email": r.email,
        "guest": r.guest,
        "guestDays": r.guest_days,
        "problem": r.problem(),
    }))
}

async fn by_id(state: &AppState, id: i64) -> AppResult<InviteRow> {
    sqlx::query_as(&format!("SELECT {INVITE_COLS} FROM invites WHERE id = ?"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Invitation introuvable"))
}

/// GET /api/admin/invites
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let rows: Vec<InviteRow> =
        sqlx::query_as(&format!("SELECT {INVITE_COLS} FROM invites ORDER BY id DESC")).fetch_all(&state.db).await?;
    let mut out = Vec::new();
    for r in &rows {
        out.push(admin_json(&state, r).await?);
    }
    Ok(Json(json!({ "invites": out })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewInvite {
    #[serde(default)]
    note: String,
    #[serde(default)]
    email_domains: String,
    #[serde(default)]
    room_ids: Vec<i64>,
    max_uses: Option<i32>,
    /// Durée de validité en jours (absente : sans limite).
    expires_in_days: Option<i64>,
    /// Lien pour invités : comptes invités, valables `guest_days` jours (absent : sans fin).
    #[serde(default)]
    guest: bool,
    guest_days: Option<i32>,
    /// Adresses à inviter par email (une invitation personnelle chacune) ; vide : un lien à partager.
    #[serde(default)]
    emails: String,
}

/// POST /api/admin/invites
pub async fn create(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let input: NewInvite = parse(&body)?;
    let note = trimmed(&input.note, 120, "Note")?;
    let domains = parse_domains(&input.email_domains);
    if domains.iter().any(|d| !d.contains('.') || d.len() > 100) {
        fail!(bad_request, "Domaine invalide (ex. exemple.fr)");
    }
    let mut rooms = Vec::new();
    for id in input.room_ids.into_iter().take(20) {
        let kind: Option<String> = sqlx::query_scalar("SELECT type FROM rooms WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
        match kind.as_deref() {
            Some("public") | Some("private") => rooms.push(id),
            _ => fail!(bad_request, "Canal introuvable"),
        }
    }
    if input.max_uses.is_some_and(|m| !(1..=10_000).contains(&m)) {
        fail!(bad_request, "Nombre d'utilisations : de 1 à 10 000");
    }
    if input.expires_in_days.is_some_and(|d| !(1..=365).contains(&d)) {
        fail!(bad_request, "Validité : de 1 à 365 jours");
    }
    if input.guest && input.guest_days.is_some_and(|d| !(1..=3650).contains(&d)) {
        fail!(bad_request, "Durée des comptes invités : de 1 à 3650 jours");
    }
    let guest_days = input.guest_days.filter(|_| input.guest);
    // Invitations par email : une par adresse, valable une fois, adresse imposée.
    let mut emails = Vec::new();
    for raw in input.emails.split([',', ';', '\n', ' ']).filter(|s| !s.trim().is_empty()) {
        let Some(e) = clean_email(raw)? else { continue };
        let domain = e.rsplit('@').next().unwrap_or("");
        if !domains.is_empty() && !domains.iter().any(|d| d == domain) {
            fail!(bad_request, "{} n'est pas dans les domaines autorisés", e);
        }
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ?").bind(&e).fetch_optional(&state.db).await?;
        if taken.is_some() {
            fail!(conflict, "{} a déjà un compte", e);
        }
        if !emails.contains(&e) {
            emails.push(e);
        }
    }
    if emails.len() > 100 {
        fail!(bad_request, "100 adresses au plus à la fois");
    }
    let mail_cfg = if emails.is_empty() { None } else { Some(super::emails::required(&state).await?) };

    let now = now_ms();
    let insert = |email: Option<String>, max_uses: Option<i32>| {
        sqlx::query(
            "INSERT INTO invites (token, note, email_domains, room_ids, max_uses, expires_at, created_by, created_at, email, guest, guest_days)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_token())
        .bind(note.clone())
        .bind(domains.join(", "))
        .bind(serde_json::to_string(&rooms).unwrap_or_else(|_| "[]".into()))
        .bind(max_uses)
        .bind(input.expires_in_days.map(|d| now + d * 86_400_000))
        .bind(admin.id)
        .bind(now)
        .bind(email)
        .bind(input.guest)
        .bind(guest_days)
    };
    if let Some(cfg) = mail_cfg {
        let base = match &cfg.site_url {
            Some(s) => s.clone(),
            None => super::sso::base_url(&state, &headers)?,
        };
        let mut out = Vec::new();
        for e in &emails {
            let id = insert(Some(e.clone()), Some(1)).execute(&state.db).await?.last_insert_id() as i64;
            let row = by_id(&state, id).await?;
            send_invite(&cfg, &base, &row, &admin.display_name);
            out.push(admin_json(&state, &row).await?);
        }
        return Ok((StatusCode::CREATED, Json(json!({ "invites": out, "sent": out.len() }))).into_response());
    }
    let id = insert(None, input.max_uses).execute(&state.db).await?.last_insert_id() as i64;
    let row = by_id(&state, id).await?;
    Ok((StatusCode::CREATED, Json(json!({ "invite": admin_json(&state, &row).await? }))).into_response())
}

fn send_invite(cfg: &crate::mail::MailConfig, base: &str, r: &InviteRow, from_name: &str) {
    use crate::mail;
    let Some(to) = r.email.clone() else { return };
    let link = format!("{base}/?invite={}", r.token);
    let mut paragraphs = vec![format!(
        "{} vous invite à rejoindre Causerie, la messagerie de l'équipe.",
        mail::escape(from_name)
    )];
    if !r.note.is_empty() {
        paragraphs.push(format!("« {} »", mail::escape(&r.note)));
    }
    paragraphs.push(match r.expires_at {
        Some(_) => "Cliquez sur le bouton pour choisir votre identifiant et votre mot de passe. Le lien est personnel et a une durée limitée.".into(),
        None => "Cliquez sur le bouton pour choisir votre identifiant et votre mot de passe. Le lien est personnel.".into(),
    });
    let html = mail::layout("Invitation à Causerie", &paragraphs, Some(("Créer mon compte", &link)), "Email envoyé automatiquement par Causerie.");
    let text = format!("{from_name} vous invite à rejoindre Causerie.\n\nCréez votre compte avec ce lien personnel :\n{link}\n");
    mail::send_later(cfg.clone(), mail::Email { to, subject: format!("{from_name} vous invite sur Causerie"), text, html });
}

#[derive(Deserialize)]
pub struct UpdateInvite {
    revoked: Option<bool>,
}

/// PATCH /api/admin/invites/{id} : retirer (ou rétablir) un lien.
pub async fn update(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>, body: Bytes) -> AppResult<Json<Value>> {
    let input: UpdateInvite = parse(&body)?;
    by_id(&state, id).await?;
    if let Some(r) = input.revoked {
        sqlx::query("UPDATE invites SET revoked = ? WHERE id = ?").bind(r).bind(id).execute(&state.db).await?;
    }
    Ok(Json(json!({ "invite": admin_json(&state, &by_id(&state, id).await?).await? })))
}

/// DELETE /api/admin/invites/{id} (les comptes déjà créés restent).
pub async fn remove(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    by_id(&state, id).await?;
    sqlx::query("DELETE FROM invites WHERE id = ?").bind(id).execute(&state.db).await?;
    Ok(ok())
}

async fn by_token(state: &AppState, token: &str) -> AppResult<InviteRow> {
    if token.len() != 43 {
        fail!(not_found, "Invitation inconnue");
    }
    sqlx::query_as(&format!("SELECT {INVITE_COLS} FROM invites WHERE token = ?"))
        .bind(token)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("Invitation inconnue"))
}

/// GET /api/invites/{token} : ce que la page d'inscription doit afficher.
pub async fn info(State(state): State<AppState>, Path(token): Path<String>) -> AppResult<Json<Value>> {
    let r = by_token(&state, &token).await?;
    if let Some(p) = r.problem() {
        fail!(gone, "{}", p);
    }
    let domains = r.domains();
    Ok(Json(json!({
        "note": r.note,
        "emailDomains": domains,
        "emailRequired": !domains.is_empty(),
        "email": r.email,
        "guest": r.guest,
        "guestDays": r.guest_days,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Accept {
    #[serde(default)]
    username: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    client: Option<String>,
}

/// POST /api/invites/{token}/accept : crée le compte et ouvre la session.
pub async fn accept(
    State(state): State<AppState>,
    Path(token): Path<String>,
    crate::limits::ClientIp(ip): crate::limits::ClientIp,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let input: Accept = parse(&body)?;
    state.limits.take(&format!("invite:ip:{ip}"), 20, crate::limits::HOUR)?;
    let r = by_token(&state, &token).await?;
    if let Some(p) = r.problem() {
        fail!(gone, "{}", p);
    }
    // Invitation reçue par email : l'adresse est imposée, et vérifiée puisque le lien y a été envoyé.
    let fixed = r.email.is_some();
    let email = if fixed { r.email.clone() } else { clean_email(&input.email)? };
    let domains = r.domains();
    if !domains.is_empty() {
        let Some(e) = &email else { fail!(bad_request, "Adresse email obligatoire pour cette invitation") };
        let domain = e.rsplit('@').next().unwrap_or("");
        if !domains.iter().any(|d| d == domain) {
            let list = domains.iter().map(|d| format!("@{d}")).collect::<Vec<_>>().join(", ");
            fail!(forbidden, "Cette invitation est réservée aux adresses {}", list);
        }
    }
    let display = trimmed(&input.display_name, 64, "Nom affiché")?;
    let app = input.client.as_deref() == Some("app");
    let declared = email.is_some() && !fixed;
    let (id, response) =
        create_invited_user(&state, r.id, &input.username, &display, &input.password, email, fixed, &r.rooms(), app).await?;
    // Adresse saisie par la personne : un lien de confirmation, si l'envoi d'emails est réglé.
    if declared && crate::mail::current(&state).await?.is_some() {
        if let Err(e) = super::emails::send_verification(&state, id, Some(&headers)).await {
            tracing::warn!("lien de confirmation non envoyé : {}", e.message);
        }
    }
    Ok(response)
}
