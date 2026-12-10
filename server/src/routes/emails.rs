//! Emails envoyés par Causerie : réglages de l'administration, vérification d'adresse,
//! mot de passe oublié, invitations par email et résumé des messages manqués.

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    account::{check_password, clean_email},
    ok, parse, trimmed,
};
use crate::{
    auth::{hash_password, new_token, sha256_hex, AdminUser, AuthUser},
    error::{AppError, AppResult},
    fail,
    mail::{self, Email, MailConfig, ENV_CONFIG},
    model::get_user,
    state::{now_ms, AppState},
};

/// Configuration en vigueur, ou erreur lisible si l'envoi d'emails n'est pas réglé.
pub async fn required(state: &AppState) -> AppResult<MailConfig> {
    mail::current(state).await?.ok_or_else(|| AppError {
        status: StatusCode::SERVICE_UNAVAILABLE,
        message: "L'envoi d'emails n'est pas configuré : voir Administration › Emails".into(),
    })
}

/// Adresse du site pour les liens : réglage, sinon adresse de la requête.
fn site(cfg: &MailConfig, state: &AppState, headers: Option<&HeaderMap>) -> AppResult<String> {
    if let Some(s) = &cfg.site_url {
        return Ok(s.clone());
    }
    // Jamais l'hôte de la requête : n'importe qui peut l'écrire, et le lien (réinitialisation
    // du mot de passe…) partirait alors vers un autre site.
    let _ = headers;
    state
        .config
        .public_url
        .clone()
        .ok_or_else(|| AppError::bad_request("Adresse du site inconnue (réglez-la dans Administration › Emails, ou PUBLIC_URL)"))
}

const FOOTER: &str = "Email envoyé automatiquement par Causerie.";

/* Liens à usage unique ------------------------------------------------------------ */

/// Crée un lien (vérification ou mot de passe) ; renvoie le jeton en clair, seul son empreinte est gardée.
async fn issue(state: &AppState, user_id: i64, kind: &str, email: &str, valid_ms: i64) -> AppResult<String> {
    let token = new_token();
    let now = now_ms();
    sqlx::query("DELETE FROM email_tokens WHERE user_id = ? AND kind = ?").bind(user_id).bind(kind).execute(&state.db).await?;
    sqlx::query("INSERT INTO email_tokens (token_hash, user_id, kind, email, expires_at, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(sha256_hex(&token))
        .bind(user_id)
        .bind(kind)
        .bind(email)
        .bind(now + valid_ms)
        .bind(now)
        .execute(&state.db)
        .await?;
    Ok(token)
}

/// Consomme un lien : (utilisateur, adresse) s'il est valable.
async fn redeem(state: &AppState, token: &str, kind: &str) -> AppResult<(i64, String)> {
    let hash = sha256_hex(token.trim());
    let row: Option<(i64, String, i64)> =
        sqlx::query_as("SELECT user_id, email, expires_at FROM email_tokens WHERE token_hash = ? AND kind = ?")
            .bind(&hash)
            .bind(kind)
            .fetch_optional(&state.db)
            .await?;
    let Some((user_id, email, exp)) = row else { fail!(bad_request, "Lien invalide ou déjà utilisé") };
    sqlx::query("DELETE FROM email_tokens WHERE token_hash = ?").bind(&hash).execute(&state.db).await?;
    if exp < now_ms() {
        fail!(bad_request, "Ce lien a expiré : demandez-en un nouveau");
    }
    Ok((user_id, email))
}

/// Envoie un lien de confirmation à l'adresse (non vérifiée) du compte.
pub async fn send_verification(state: &AppState, user_id: i64, headers: Option<&HeaderMap>) -> AppResult<()> {
    let cfg = required(state).await?;
    let Some(user) = get_user(state, user_id).await? else { fail!(not_found, "Utilisateur introuvable") };
    let Some(email) = user.email.clone() else { fail!(bad_request, "Aucune adresse email sur ce compte") };
    let base = site(&cfg, state, headers)?;
    let token = issue(state, user_id, "verify", &email, 2 * 86_400_000).await?;
    let link = format!("{base}/?verify={token}");
    let html = mail::layout(
        "Confirmez votre adresse email",
        &[
            format!("Bonjour {},", mail::escape(&user.display_name)),
            "Cliquez sur le bouton pour confirmer que cette adresse est bien la vôtre. Le lien est valable 2 jours.".into(),
        ],
        Some(("Confirmer mon adresse", &link)),
        FOOTER,
    );
    let text = format!(
        "Bonjour {},\n\nPour confirmer votre adresse email sur Causerie, ouvrez ce lien (valable 2 jours) :\n{link}\n",
        user.display_name
    );
    mail::send_later(cfg, Email { to: email, subject: "Confirmez votre adresse email".into(), text, html });
    Ok(())
}

/* Réglages (administration) -------------------------------------------------------- */

/// GET /api/admin/mail
pub async fn admin_get(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    if let Some(env) = &*ENV_CONFIG {
        return Ok(Json(match env {
            Ok(c) => json!({
                "source": "env", "enabled": true,
                "provider": match c.provider { mail::Provider::Smtp { .. } => "smtp", mail::Provider::Graph { .. } => "graph", mail::Provider::Gmail { .. } => "gmail" },
                "from": c.from, "fromName": c.from_name, "siteUrl": c.site_url,
            }),
            Err(e) => json!({ "source": "env", "enabled": false, "error": e }),
        }));
    }
    let r = mail::settings_row(&state).await?;
    let Some(r) = r else {
        return Ok(Json(json!({
            "source": "admin", "enabled": false, "provider": "smtp", "from": "", "fromName": "Causerie",
            "siteUrl": state.config.public_url, "smtpHost": "", "smtpPort": 587, "smtpSecurity": "starttls",
            "smtpUsername": "", "hasSmtpPassword": false, "graphTenant": "", "graphClientId": "",
            "hasGraphSecret": false, "gmailServiceAccount": null,
        })));
    };
    let gmail = r.gmail_key.as_deref().and_then(|k| mail::GmailKey::parse(k).ok()).map(|k| k.client_email);
    Ok(Json(json!({
        "source": "admin",
        "enabled": r.enabled,
        "provider": r.provider,
        "from": r.from_address,
        "fromName": r.from_name,
        "siteUrl": state.config.public_url.clone().unwrap_or(r.site_url.clone()),
        "siteUrlFixed": state.config.public_url.is_some(),
        "smtpHost": r.smtp_host,
        "smtpPort": r.smtp_port,
        "smtpSecurity": r.smtp_security,
        "smtpUsername": r.smtp_username,
        "hasSmtpPassword": !r.smtp_password.is_empty(),
        "graphTenant": r.graph_tenant,
        "graphClientId": r.graph_client_id,
        "hasGraphSecret": !r.graph_client_secret.is_empty(),
        "gmailServiceAccount": gmail,
        "problem": if r.enabled { mail::from_row(&state, &r).err() } else { None },
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMail {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    from_name: String,
    #[serde(default)]
    site_url: String,
    #[serde(default)]
    smtp_host: String,
    smtp_port: Option<i32>,
    #[serde(default)]
    smtp_security: String,
    #[serde(default)]
    smtp_username: String,
    /// Vide : on garde le mot de passe enregistré.
    #[serde(default)]
    smtp_password: String,
    #[serde(default)]
    graph_tenant: String,
    #[serde(default)]
    graph_client_id: String,
    #[serde(default)]
    graph_client_secret: String,
    /// Contenu du fichier JSON du compte de service ; vide : on garde la clé enregistrée.
    #[serde(default)]
    gmail_key: String,
}

/// PUT /api/admin/mail
pub async fn admin_save(
    State(state): State<AppState>,
    _admin: AdminUser,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Json<Value>> {
    if ENV_CONFIG.is_some() {
        fail!(conflict, "Les emails sont réglés par les variables d'environnement du serveur");
    }
    let input: SaveMail = parse(&body)?;
    if !matches!(input.provider.as_str(), "smtp" | "graph" | "gmail") {
        fail!(bad_request, "Mode d'envoi inconnu");
    }
    if !matches!(input.smtp_security.as_str(), "starttls" | "tls" | "none") {
        fail!(bad_request, "Chiffrement SMTP inconnu");
    }
    let from = clean_email(&input.from)?.unwrap_or_default();
    let port = input.smtp_port.unwrap_or(587);
    if !(1..=65535).contains(&port) {
        fail!(bad_request, "Port SMTP invalide");
    }
    if !input.gmail_key.trim().is_empty() {
        mail::GmailKey::parse(input.gmail_key.trim()).map_err(AppError::bad_request)?;
    }
    // L'adresse du site, si elle n'est pas donnée, est celle par laquelle l'admin consulte la page.
    let mut site_url = input.site_url.trim().trim_end_matches('/').to_string();
    if site_url.is_empty() {
        site_url = super::sso::base_url(&state, &headers).unwrap_or_default();
    }
    if !site_url.is_empty() && !site_url.starts_with("http://") && !site_url.starts_with("https://") {
        fail!(bad_request, "Adresse du site : elle doit commencer par https://");
    }
    let old = mail::settings_row(&state).await?;
    let keep = |new: &str, old: Option<&String>| if new.is_empty() { old.cloned().unwrap_or_default() } else { new.to_string() };
    let smtp_password = keep(&input.smtp_password, old.as_ref().map(|o| &o.smtp_password));
    let graph_secret = keep(input.graph_client_secret.trim(), old.as_ref().map(|o| &o.graph_client_secret));
    let gmail_key = if input.gmail_key.trim().is_empty() {
        old.as_ref().and_then(|o| o.gmail_key.clone())
    } else {
        Some(input.gmail_key.trim().to_string())
    };
    sqlx::query(
        "INSERT INTO mail_settings (id, enabled, provider, from_address, from_name, site_url, smtp_host, smtp_port, smtp_security, \
           smtp_username, smtp_password, graph_tenant, graph_client_id, graph_client_secret, gmail_key, updated_at) \
         VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE enabled = VALUES(enabled), provider = VALUES(provider), from_address = VALUES(from_address), \
           from_name = VALUES(from_name), site_url = VALUES(site_url), smtp_host = VALUES(smtp_host), smtp_port = VALUES(smtp_port), \
           smtp_security = VALUES(smtp_security), smtp_username = VALUES(smtp_username), smtp_password = VALUES(smtp_password), \
           graph_tenant = VALUES(graph_tenant), graph_client_id = VALUES(graph_client_id), \
           graph_client_secret = VALUES(graph_client_secret), gmail_key = VALUES(gmail_key), updated_at = VALUES(updated_at)",
    )
    .bind(input.enabled)
    .bind(&input.provider)
    .bind(&from)
    .bind(trimmed(&input.from_name, 80, "Nom de l'expéditeur")?)
    .bind(&site_url)
    .bind(input.smtp_host.trim())
    .bind(port)
    .bind(&input.smtp_security)
    .bind(input.smtp_username.trim())
    .bind(smtp_password)
    .bind(input.graph_tenant.trim())
    .bind(input.graph_client_id.trim())
    .bind(graph_secret)
    .bind(gmail_key)
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    if input.enabled {
        let row = mail::settings_row(&state).await?.ok_or_else(|| AppError::internal("réglages introuvables"))?;
        if let Err(e) = mail::from_row(&state, &row) {
            sqlx::query("UPDATE mail_settings SET enabled = FALSE WHERE id = 1").execute(&state.db).await?;
            fail!(bad_request, "{} (envoi laissé désactivé)", e);
        }
    }
    admin_get(State(state), _admin).await
}

#[derive(Deserialize)]
pub struct TestMail {
    #[serde(default)]
    to: String,
}

/// POST /api/admin/mail/test : envoie un email d'essai et attend la réponse du serveur d'envoi.
pub async fn admin_test(State(state): State<AppState>, AdminUser(admin): AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: TestMail = parse(&body)?;
    let to = clean_email(&input.to)?.ok_or_else(|| AppError::bad_request("Adresse du destinataire manquante"))?;
    let cfg = match &*ENV_CONFIG {
        Some(Ok(c)) => c.clone(),
        Some(Err(e)) => fail!(bad_request, "{}", e),
        None => {
            let r = mail::settings_row(&state).await?.ok_or_else(|| AppError::bad_request("Enregistrez d'abord les réglages"))?;
            mail::from_row(&state, &r).map_err(AppError::bad_request)?
        }
    };
    let html = mail::layout(
        "Email de test",
        &[format!("Cet email a été demandé par {} pour vérifier les réglages d'envoi de Causerie. Tout fonctionne.", mail::escape(&admin.display_name))],
        None,
        FOOTER,
    );
    let mail = Email { to, subject: "Causerie : email de test".into(), text: "Les réglages d'envoi d'emails de Causerie fonctionnent.".into(), html };
    Ok(Json(match mail::send(&cfg, &mail).await {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }))
}

/* Adresse email du compte ---------------------------------------------------------- */

#[derive(Deserialize)]
pub struct EmailInput {
    #[serde(default)]
    email: String,
    /// Mot de passe actuel : changer d'adresse ouvre la voie à « mot de passe oublié ».
    #[serde(default)]
    password: String,
}

/// PUT /api/me/email : chacun change son adresse ; elle reste « non vérifiée » jusqu'au clic sur le lien.
pub async fn set_own(State(state): State<AppState>, user: AuthUser, headers: HeaderMap, body: Bytes) -> AppResult<Json<Value>> {
    let input: EmailInput = parse(&body)?;
    let email = clean_email(&input.email)?;
    if let Some(e) = &email {
        let taken: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = ? AND id <> ?")
            .bind(e)
            .bind(user.id)
            .fetch_optional(&state.db)
            .await?;
        if taken.is_some() {
            fail!(conflict, "Cette adresse email est déjà utilisée par un autre compte");
        }
    }
    let current = get_user(&state, user.id).await?.and_then(|u| u.email);
    if current == email {
        return Ok(Json(json!({ "sent": false })));
    }
    // Une session volée ne doit pas suffire à détourner le compte. (Comptes SSO « ! » : pas de mot de passe.)
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(user.id).fetch_one(&state.db).await?;
    if !hash.starts_with('!') && !crate::auth::verify_password(input.password.clone(), hash).await {
        fail!(forbidden, "Mot de passe incorrect");
    }
    super::audit::log(&state, user.id, "auth.email_changed", "", json!({})).await;
    sqlx::query("UPDATE users SET email = ?, email_verified = FALSE WHERE id = ?").bind(&email).bind(user.id).execute(&state.db).await?;
    sqlx::query("DELETE FROM email_tokens WHERE user_id = ?").bind(user.id).execute(&state.db).await?;
    let sent = email.is_some() && mail::current(&state).await?.is_some();
    if sent {
        send_verification(&state, user.id, Some(&headers)).await?;
    }
    Ok(Json(json!({ "sent": sent })))
}

/// POST /api/me/email/verify : renvoyer le lien de confirmation.
pub async fn resend(State(state): State<AppState>, user: AuthUser, headers: HeaderMap) -> AppResult<Json<Value>> {
    let recent: Option<i64> =
        sqlx::query_scalar("SELECT created_at FROM email_tokens WHERE user_id = ? AND kind = 'verify'")
            .bind(user.id)
            .fetch_optional(&state.db)
            .await?;
    if recent.is_some_and(|t| now_ms() - t < 60_000) {
        fail!(bad_request, "Un lien vient d'être envoyé : patientez une minute");
    }
    send_verification(&state, user.id, Some(&headers)).await?;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct TokenInput {
    #[serde(default)]
    token: String,
}

/// POST /api/auth/email/verify : le lien reçu par email (fonctionne aussi sans être connecté).
pub async fn verify(State(state): State<AppState>, body: Bytes) -> AppResult<Json<Value>> {
    let input: TokenInput = parse(&body)?;
    let (user_id, email) = redeem(&state, &input.token, "verify").await?;
    let changed = sqlx::query("UPDATE users SET email_verified = TRUE WHERE id = ? AND email = ?")
        .bind(user_id)
        .bind(&email)
        .execute(&state.db)
        .await?
        .rows_affected();
    if changed == 0 {
        fail!(bad_request, "L'adresse du compte a changé depuis l'envoi de ce lien");
    }
    state.hub.send_to_user(user_id, &json!({ "type": "me.updated" })).await;
    Ok(Json(json!({ "ok": true, "email": email })))
}

/* Mot de passe oublié -------------------------------------------------------------- */

#[derive(Deserialize)]
pub struct Forgot {
    #[serde(default)]
    login: String,
}

/// POST /api/auth/password/forgot : répond toujours la même chose, que le compte existe ou non.
pub async fn forgot(
    State(state): State<AppState>,
    crate::limits::ClientIp(ip): crate::limits::ClientIp,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let input: Forgot = parse(&body)?;
    state.limits.take(&format!("forgot:ip:{ip}"), 10, crate::limits::HOUR)?;
    let cfg = required(&state).await?;
    let login = input.login.trim().to_lowercase();
    if login.is_empty() {
        fail!(bad_request, "Indiquez votre identifiant ou votre adresse email");
    }
    let row: Option<(i64, String, String, String)> = sqlx::query_as(
        "SELECT id, display_name, email, password_hash FROM users \
         WHERE (LOWER(username) = ? OR email = ?) AND email IS NOT NULL AND email_verified AND NOT disabled AND NOT bot",
    )
    .bind(&login)
    .bind(&login)
    .fetch_optional(&state.db)
    .await?;
    // Comptes SSO (« ! ») : pas de mot de passe à réinitialiser.
    if let Some((id, name, email, hash)) = row.filter(|r| !r.3.starts_with('!')) {
        let recent: Option<i64> = sqlx::query_scalar("SELECT created_at FROM email_tokens WHERE user_id = ? AND kind = 'reset'")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
        let _ = hash;
        if recent.is_none_or(|t| now_ms() - t > 120_000) {
            let base = site(&cfg, &state, Some(&headers))?;
            let token = issue(&state, id, "reset", &email, 3_600_000).await?;
            let link = format!("{base}/?reset={token}");
            let html = mail::layout(
                "Nouveau mot de passe",
                &[
                    format!("Bonjour {},", mail::escape(&name)),
                    "Quelqu'un (vous, sans doute) a demandé à changer le mot de passe de votre compte Causerie. Le lien est valable une heure.".into(),
                    "Si vous n'avez rien demandé, ignorez cet email : votre mot de passe reste le même.".into(),
                ],
                Some(("Choisir un nouveau mot de passe", &link)),
                FOOTER,
            );
            let text = format!(
                "Bonjour {name},\n\nPour choisir un nouveau mot de passe Causerie, ouvrez ce lien (valable une heure) :\n{link}\n\n\
                 Si vous n'avez rien demandé, ignorez cet email."
            );
            mail::send_later(cfg, Email { to: email, subject: "Causerie : nouveau mot de passe".into(), text, html });
        }
    }
    Ok(ok())
}

#[derive(Deserialize)]
pub struct Reset {
    #[serde(default)]
    token: String,
    #[serde(default)]
    password: String,
}

/// POST /api/auth/password/reset : nouveau mot de passe ; toutes les sessions sont fermées.
pub async fn reset(State(state): State<AppState>, body: Bytes) -> AppResult<Json<Value>> {
    let input: Reset = parse(&body)?;
    check_password(&input.password)?;
    let (user_id, _) = redeem(&state, &input.token, "reset").await?;
    let hash = hash_password(input.password).await?;
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?").bind(hash).bind(user_id).execute(&state.db).await?;
    crate::auth::revoke_access(&state, user_id, None).await?;
    super::audit::log(&state, user_id, "auth.password_reset", "", json!({})).await;
    Ok(ok())
}

/* Messages manqués --------------------------------------------------------------------- */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyInput {
    minutes: i32,
}

/// PUT /api/me/email-notifications : délai avant l'email (0 : jamais).
pub async fn set_notify(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: NotifyInput = parse(&body)?;
    if !matches!(input.minutes, 0 | 15 | 60 | 240 | 1440) {
        fail!(bad_request, "Délai inconnu");
    }
    sqlx::query("UPDATE users SET email_notify_minutes = ? WHERE id = ?").bind(input.minutes).bind(user.id).execute(&state.db).await?;
    Ok(ok())
}

#[derive(sqlx::FromRow)]
struct Missed {
    id: i64,
    room_id: i64,
    parent_id: Option<i64>,
    body: String,
    author: Option<String>,
    bot_name: Option<String>,
    room_type: String,
    room_name: Option<String>,
    mentioned: bool,
}

/// Tâche de fond (toutes les minutes) : à qui n'a aucune fenêtre active, un email résume
/// les mentions et messages directs non lus, une fois le délai choisi écoulé.
pub async fn run_digest(state: &AppState) {
    if let Err(e) = digest(state).await {
        tracing::warn!("emails de messages manqués : {}", e.message);
    }
}

async fn digest(state: &AppState) -> AppResult<()> {
    let Some(cfg) = mail::current(state).await? else { return Ok(()) };
    let now = now_ms();
    let users: Vec<(i64, String, String, i32, i64, i64)> = sqlx::query_as(
        "SELECT id, display_name, email, email_notify_minutes, email_notified_id, email_last_at FROM users \
         WHERE email IS NOT NULL AND email_verified AND NOT disabled AND NOT bot AND email_notify_minutes > 0",
    )
    .fetch_all(&state.db)
    .await?;
    for (uid, name, email, minutes, done_id, last_at) in users {
        let delay = i64::from(minutes) * 60_000;
        if now - last_at < delay || state.hub.is_active(uid).await {
            continue;
        }
        let rows: Vec<Missed> = sqlx::query_as(
            "SELECT m.id, m.room_id, m.parent_id, m.body, u.display_name AS author, m.bot_name, r.type AS room_type, r.name AS room_name, \
               EXISTS (SELECT 1 FROM mentions x WHERE x.message_id = m.id AND x.user_id = ?) AS mentioned \
             FROM messages m \
             JOIN room_members rm ON rm.room_id = m.room_id AND rm.user_id = ? \
             JOIN rooms r ON r.id = m.room_id \
             LEFT JOIN users u ON u.id = m.user_id \
             WHERE m.id > ? AND m.id > rm.last_read_id AND m.created_at <= ? AND (m.user_id IS NULL OR m.user_id <> ?) \
               AND rm.notify <> 'none' \
               AND (r.type = 'dm' OR EXISTS (SELECT 1 FROM mentions x WHERE x.message_id = m.id AND x.user_id = ?)) \
             ORDER BY m.id LIMIT 30",
        )
        .bind(uid)
        .bind(uid)
        .bind(done_id)
        .bind(now - delay)
        .bind(uid)
        .bind(uid)
        .fetch_all(&state.db)
        .await?;
        let Some(last) = rows.last().map(|r| r.id) else { continue };
        // Marqué traité avant l'envoi : jamais deux fois le même résumé.
        sqlx::query("UPDATE users SET email_notified_id = ?, email_last_at = ? WHERE id = ?")
            .bind(last)
            .bind(now)
            .bind(uid)
            .execute(&state.db)
            .await?;
        mail::send_later(cfg.clone(), digest_email(&cfg, &name, &email, &rows));
    }
    Ok(())
}

fn digest_email(cfg: &MailConfig, name: &str, to: &str, rows: &[Missed]) -> Email {
    let mut html_items = Vec::new();
    let mut text = format!("Bonjour {name},\n\nVous avez des messages non lus sur Causerie :\n\n");
    for r in rows {
        let author = r.author.clone().or_else(|| r.bot_name.clone()).unwrap_or_else(|| "?".into());
        let place = if r.room_type == "dm" {
            "message direct".to_string()
        } else {
            format!("#{}{}", r.room_name.clone().unwrap_or_default(), if r.parent_id.is_some() { " (fil)" } else { "" })
        };
        let mut excerpt: String = r.body.chars().take(240).collect();
        if r.body.chars().count() > 240 {
            excerpt.push('…');
        }
        let tag = if r.mentioned { " · vous êtes mentionné" } else { "" };
        let link = cfg.site_url.as_ref().map(|s| format!("{s}/?m={}", r.id));
        let excerpt_html = mail::escape(&excerpt).replace('\n', "<br>");
        html_items.push(format!(
            "<span style=\"color:#66788a;font-size:13px\">{} — {}{}</span><br>{}{}",
            mail::escape(&author),
            mail::escape(&place),
            tag,
            excerpt_html,
            link.as_ref().map(|l| format!(" <a href=\"{}\" style=\"color:#1f7a8c\">Ouvrir</a>", mail::escape(l))).unwrap_or_default()
        ));
        text.push_str(&format!("{author} — {place}{tag}\n{excerpt}\n{}\n\n", link.unwrap_or_default()));
        let _ = r.room_id;
    }
    let count = rows.len();
    let subject = if count == 1 { "1 message non lu sur Causerie".to_string() } else { format!("{count} messages non lus sur Causerie") };
    let mut paragraphs = vec![format!("Bonjour {},", mail::escape(name)), "Pendant votre absence :".into()];
    paragraphs.extend(html_items);
    let footer = "Pour changer la fréquence de ces emails ou les couper : Causerie › Mon profil › Emails.";
    let html = mail::layout(&subject, &paragraphs, cfg.site_url.as_deref().map(|s| ("Ouvrir Causerie", s)), footer);
    text.push_str(footer);
    Email { to: to.to_string(), subject, text, html }
}
