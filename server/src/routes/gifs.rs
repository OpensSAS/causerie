//! GIF animés dans les messages, avec Giphy ou Klipy.
//!
//! Les deux fournisseurs exigent que la recherche et l'affichage partent de l'appareil de la
//! personne (pas de relais ni de copie par le serveur) : Causerie garde seulement le réglage
//! (fournisseur et clé) et le donne aux personnes connectées. Un GIF est envoyé sous la forme
//! de son adresse chez le fournisseur ; l'interface l'affiche comme une image.

use axum::{body::Bytes, extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{parse, trimmed};
use crate::{
    auth::{AdminUser, AuthUser},
    error::AppResult,
    fail,
    state::AppState,
};

#[derive(Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct Settings {
    /// "" (désactivé), "giphy" ou "klipy".
    #[serde(default)]
    provider: String,
    #[serde(default)]
    api_key: String,
    /// Filtre de contenu : "strict" (tout public), "moyen" ou "aucun".
    #[serde(default = "strict")]
    filter: String,
}

fn strict() -> String {
    "strict".into()
}

async fn load(state: &AppState) -> AppResult<Settings> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM site_settings WHERE name = 'gifs'").fetch_optional(&state.db).await?;
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or(Settings { filter: strict(), ..Settings::default() }))
}

fn client_json(s: &Settings) -> Value {
    let on = !s.provider.is_empty() && !s.api_key.is_empty();
    json!({ "provider": if on { s.provider.as_str() } else { "" }, "apiKey": if on { s.api_key.as_str() } else { "" }, "filter": s.filter })
}

/// GET /api/gifs/config : fournisseur et clé, pour que l'application interroge le fournisseur elle-même.
pub async fn config(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Value>> {
    Ok(Json(client_json(&load(&state).await?)))
}

/// GET /api/admin/gifs
pub async fn admin_get(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let s = load(&state).await?;
    Ok(Json(json!({ "provider": s.provider, "apiKey": s.api_key, "filter": s.filter })))
}

/// PUT /api/admin/gifs
pub async fn admin_save(State(state): State<AppState>, AdminUser(admin): AdminUser, body: Bytes) -> AppResult<Json<Value>> {
    let input: Settings = parse(&body)?;
    if !["", "giphy", "klipy"].contains(&input.provider.as_str()) {
        fail!(bad_request, "Fournisseur de GIF inconnu");
    }
    if !["strict", "moyen", "aucun"].contains(&input.filter.as_str()) {
        fail!(bad_request, "Filtre de contenu inconnu");
    }
    let key = trimmed(&input.api_key, 200, "Clé")?;
    if !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
        fail!(bad_request, "Clé invalide : lettres, chiffres, tirets seulement");
    }
    if !input.provider.is_empty() && key.is_empty() {
        fail!(bad_request, "La clé du fournisseur est obligatoire");
    }
    let s = Settings { provider: input.provider, api_key: key, filter: input.filter };
    sqlx::query("INSERT INTO site_settings (name, value) VALUES ('gifs', ?) ON DUPLICATE KEY UPDATE value = VALUES(value)")
        .bind(serde_json::to_string(&s).expect("json"))
        .execute(&state.db)
        .await?;
    tracing::info!("GIF : fournisseur « {} » réglé par {}", if s.provider.is_empty() { "aucun" } else { &s.provider }, admin.username);
    super::audit::log(&state, admin.id, "gifs.settings", &s.provider, json!({})).await;
    let mut ev = client_json(&s);
    ev["type"] = json!("gifs.updated");
    state.hub.broadcast(&ev).await;
    Ok(Json(json!({ "provider": s.provider, "apiKey": s.api_key, "filter": s.filter })))
}
