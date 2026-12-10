//! Double authentification des comptes : activation (QR code), désactivation, codes de secours,
//! et remise à zéro par un administrateur (téléphone perdu).
//!
//! Les connexions par SSO n'y passent pas : c'est au fournisseur d'identité d'exiger un second facteur.

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{audit, parse};
use crate::{
    auth::{verify_password, AdminUser, AuthUser},
    error::AppResult,
    fail,
    state::{now_ms, AppState},
    totp,
};

#[derive(sqlx::FromRow)]
struct TotpRow {
    username: String,
    password_hash: String,
    totp_secret: Option<String>,
    totp_pending: Option<String>,
    totp_recovery: Option<String>,
    totp_last_step: Option<i64>,
}

async fn row(state: &AppState, id: i64) -> AppResult<TotpRow> {
    Ok(sqlx::query_as(
        "SELECT username, password_hash, totp_secret, totp_pending, totp_recovery, totp_last_step FROM users WHERE id = ?",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?)
}

fn recovery_left(r: &TotpRow) -> usize {
    r.totp_recovery.as_deref().map(|s| s.split(',').filter(|x| !x.is_empty()).count()).unwrap_or(0)
}

/// Vérifie un code (6 chiffres, ou code de secours qui est alors consommé).
async fn check_code(state: &AppState, user_id: i64, r: &TotpRow, code: &str) -> AppResult<bool> {
    let Some(secret) = &r.totp_secret else { return Ok(true) };
    let now = now_ms();
    if totp::locked(user_id, now) {
        fail!(too_many_requests, "Trop de codes erronés : réessayez dans 10 minutes");
    }
    if let Some(step) = totp::verify(secret, code, now, r.totp_last_step) {
        sqlx::query("UPDATE users SET totp_last_step = ? WHERE id = ?").bind(step).bind(user_id).execute(&state.db).await?;
        totp::clear_failures(user_id);
        return Ok(true);
    }
    // Code de secours : chacun ne sert qu'une fois.
    let hash = totp::hash_recovery(code);
    let codes: Vec<&str> = r.totp_recovery.as_deref().unwrap_or("").split(',').filter(|x| !x.is_empty()).collect();
    if code.trim().len() >= 8 && codes.contains(&hash.as_str()) {
        let rest = codes.into_iter().filter(|c| *c != hash).collect::<Vec<_>>().join(",");
        sqlx::query("UPDATE users SET totp_recovery = ? WHERE id = ?").bind(rest).bind(user_id).execute(&state.db).await?;
        audit::log(state, user_id, "2fa.recovery_used", "", json!({})).await;
        totp::clear_failures(user_id);
        return Ok(true);
    }
    totp::record_failure(user_id, now);
    Ok(false)
}

/// À la connexion par mot de passe : `Ok(false)` s'il faut demander le code.
pub async fn check_login(state: &AppState, user_id: i64, code: Option<&str>) -> AppResult<bool> {
    let r = row(state, user_id).await?;
    if r.totp_secret.is_none() {
        return Ok(true);
    }
    let Some(code) = code.filter(|c| !c.trim().is_empty()) else { return Ok(false) };
    if !check_code(state, user_id, &r, code).await? {
        audit::log(state, user_id, "2fa.failed", "", json!({})).await;
        fail!(unauthorized, "Code incorrect");
    }
    Ok(true)
}

/// GET /api/me/2fa
pub async fn status(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Value>> {
    let r = row(&state, user.id).await?;
    Ok(Json(json!({ "enabled": r.totp_secret.is_some(), "recoveryLeft": recovery_left(&r) })))
}

/// POST /api/me/2fa/setup : nouveau secret, à confirmer par un premier code.
pub async fn setup(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: CodeInput = if body.is_empty() { CodeInput::default() } else { parse(&body)? };
    let r = row(&state, user.id).await?;
    if r.totp_secret.is_some() {
        fail!(conflict, "La double authentification est déjà active");
    }
    // Avec une session volée, on ne doit pas pouvoir poser sa propre 2FA et enfermer le propriétaire.
    check_password(&state, &r, &input.password).await?;
    let secret = totp::new_secret();
    sqlx::query("UPDATE users SET totp_pending = ? WHERE id = ?").bind(&secret).bind(user.id).execute(&state.db).await?;
    let issuer = super::branding::site_name(&state).await;
    Ok(Json(json!({ "secret": secret, "uri": totp::uri(&issuer, &r.username, &secret) })))
}

#[derive(Deserialize, Default)]
pub struct CodeInput {
    #[serde(default)]
    code: String,
    #[serde(default)]
    password: String,
}

/// POST /api/me/2fa/enable { code }
pub async fn enable(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: CodeInput = parse(&body)?;
    let r = row(&state, user.id).await?;
    let Some(pending) = r.totp_pending.clone() else { fail!(bad_request, "Commencez par scanner le QR code") };
    let Some(step) = totp::verify(&pending, &input.code, now_ms(), None) else {
        fail!(bad_request, "Code incorrect : vérifiez l'heure de votre téléphone et réessayez")
    };
    let (codes, hashes) = totp::recovery_codes();
    sqlx::query("UPDATE users SET totp_secret = ?, totp_pending = NULL, totp_recovery = ?, totp_last_step = ? WHERE id = ?")
        .bind(&pending)
        .bind(hashes)
        .bind(step)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    audit::log(&state, user.id, "2fa.enabled", "", json!({})).await;
    Ok(Json(json!({ "enabled": true, "recoveryCodes": codes })))
}

async fn check_password(state: &AppState, r: &TotpRow, password: &str) -> AppResult<()> {
    if !verify_password(password.to_string(), r.password_hash.clone()).await {
        let _ = state;
        fail!(forbidden, "Mot de passe incorrect");
    }
    Ok(())
}

/// POST /api/me/2fa/disable { password }
pub async fn disable(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: CodeInput = parse(&body)?;
    let r = row(&state, user.id).await?;
    check_password(&state, &r, &input.password).await?;
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_recovery = NULL, totp_last_step = NULL WHERE id = ?")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    audit::log(&state, user.id, "2fa.disabled", "", json!({})).await;
    Ok(Json(json!({ "enabled": false, "recoveryLeft": 0 })))
}

/// POST /api/me/2fa/recovery { password } : nouveaux codes de secours (les anciens ne valent plus).
pub async fn new_recovery(State(state): State<AppState>, user: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: CodeInput = parse(&body)?;
    let r = row(&state, user.id).await?;
    if r.totp_secret.is_none() {
        fail!(bad_request, "La double authentification n'est pas active");
    }
    check_password(&state, &r, &input.password).await?;
    let (codes, hashes) = totp::recovery_codes();
    sqlx::query("UPDATE users SET totp_recovery = ? WHERE id = ?").bind(hashes).bind(user.id).execute(&state.db).await?;
    audit::log(&state, user.id, "2fa.recovery_renewed", "", json!({})).await;
    Ok(Json(json!({ "recoveryCodes": codes })))
}

/// DELETE /api/admin/users/{id}/2fa : téléphone perdu, l'administrateur désactive la double authentification.
pub async fn admin_reset(State(state): State<AppState>, _admin: AdminUser, Path(id): Path<i64>) -> AppResult<Json<Value>> {
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_pending = NULL, totp_recovery = NULL, totp_last_step = NULL WHERE id = ?")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Pour la liste des comptes (administration).
pub async fn enabled_ids(state: &AppState) -> AppResult<Vec<i64>> {
    Ok(sqlx::query_scalar("SELECT id FROM users WHERE totp_secret IS NOT NULL").fetch_all(&state.db).await?)
}
