mod archive;
mod auth;
mod bson;
mod config;
mod error;
mod limits;
mod mail;
mod model;
mod push;
mod realtime;
mod routes;
mod state;
mod totp;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    http::{header, HeaderName, HeaderValue, Method},
    routing::{get, post},
    Json, Router,
};
use rand::RngCore;
use serde_json::json;
use sqlx::mysql::MySqlPoolOptions;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

use crate::{config::Config, realtime::Hub, state::AppState};

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    // Niveau du journal : LOG_LEVEL = error, warn, info (défaut), debug ou trace. « debug » détaille
    // ce que fait Causerie (contenu des jetons SSO compris) sans noyer le journal sous les bibliothèques.
    // RUST_LOG, s'il est défini, garde la main (réglage fin par module).
    let level = std::env::var("LOG_LEVEL").unwrap_or_default().trim().to_lowercase();
    let filter = match level.as_str() {
        "error" => "error".to_string(),
        "warn" => "warn".to_string(),
        "debug" | "trace" => format!("info,sqlx=warn,causerie={level}"),
        _ => "info,sqlx=warn".to_string(),
    };
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| filter.into()))
        .init();
    tracing::info!("journal : niveau {}", if level.is_empty() { "info" } else { level.as_str() });

    let config = Config::from_env();
    std::fs::create_dir_all(config.data_dir.join("uploads")).expect("impossible de créer DATA_DIR");

    let db = MySqlPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&config.database_url)
        .await
        .expect("connexion à MariaDB impossible (vérifier DATABASE_URL)");
    sqlx::migrate!("./migrations").run(&db).await.expect("migration de la base impossible");

    let state = AppState {
        db,
        file_key: Arc::new(load_or_create_key(&config)),
        config: Arc::new(config),
        hub: Arc::new(Hub::default()),
        limits: Arc::new(limits::Limits::default()),
    };

    if let Err(e) = routes::groups::ensure_handles(&state).await {
        tracing::warn!("équipes : {}", e.message);
    }
    if let Err(e) = routes::roles::load(&state).await {
        tracing::warn!("rôles : {}", e.message);
    }

    // Nettoyage horaire des fichiers envoyés mais jamais utilisés.
    let cleaner = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            if let Err(e) = routes::files::clean_orphans(&cleaner).await {
                tracing::warn!("nettoyage des fichiers : {}", e.message);
            }
            if let Err(e) = routes::previews::clean_old(&cleaner).await {
                tracing::warn!("nettoyage des aperçus : {}", e.message);
            }
            if let Err(e) = routes::retention::purge(&cleaner).await {
                tracing::warn!("rétention : {}", e.message);
            }
        }
    });

    // Emails de messages manqués (mentions et messages directs non lus).
    let digester = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            routes::emails::run_digest(&digester).await;
            routes::account::expire_statuses(&digester).await;
            routes::ssosync::tick(&digester).await;
        }
    });

    // Messages programmés et rappels arrivés à échéance.
    let scheduler = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            routes::scheduled::run_due(&scheduler).await;
        }
    });

    let app = app(state.clone());
    let addr = SocketAddr::from(([0, 0, 0, 0], state.config.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("port déjà utilisé ?");
    tracing::info!("Causerie démarré sur http://localhost:{} (données : {})", state.config.port, state.config.data_dir.display());
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown()).await.expect("serveur arrêté");
}

fn app(state: AppState) -> Router {
    let origins: Vec<HeaderValue> = state.config.allowed_origins.iter().filter_map(|o| o.parse().ok()).collect();
    // Les applications (Tauri) appellent l'API depuis une autre origine, avec un jeton.
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::PUT, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
        .max_age(Duration::from_secs(3600));

    let web_dir = state.config.web_dir.clone();
    let spa = ServeDir::new(&web_dir).fallback(ServeFile::new(web_dir.join("index.html")));
    if !web_dir.join("index.html").exists() {
        tracing::warn!("interface web introuvable dans {} (compiler app/ avec « npm run build »)", web_dir.display());
    }

    // HSTS : le navigateur n'utilisera plus que HTTPS pour ce site (seulement quand le site est en HTTPS).
    let hsts = state.config.secure_cookies.then(|| HeaderValue::from_static("max-age=31536000"));

    Router::new()
        .route("/healthz", get(|| async { Json(json!({ "ok": true })) }))
        .route("/ws", get(realtime::ws_handler))
        .nest("/api", routes::router(state.clone()).layer(cors))
        .merge(public_api())
        .fallback_service(spa)
        .layer(SetResponseHeaderLayer::if_not_present(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::if_not_present(header::REFERRER_POLICY, HeaderValue::from_static("same-origin")))
        .layer(SetResponseHeaderLayer::if_not_present(HeaderName::from_static("x-frame-options"), HeaderValue::from_static("DENY")))
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP)))
        .layer(SetResponseHeaderLayer::if_not_present(header::STRICT_TRANSPORT_SECURITY, hsts))
        .with_state(state)
}

/// Politique de sécurité du contenu : le navigateur n'exécute que les scripts servis par Causerie,
/// donc un texte malveillant glissé dans un message ne peut pas devenir du code.
/// (Les fichiers joints ont leur propre politique, plus stricte encore.)
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob: https:; media-src 'self' blob:; font-src 'self' data:; connect-src 'self' ws: wss: https://api.giphy.com https://api.klipy.com; \
frame-src https://www.youtube-nocookie.com; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

/// Points d'entrée des assistants IA (MCP et OAuth), appelés hors du navigateur de Causerie,
/// avec un jeton Bearer et jamais de cookie : ouverts à toutes les origines.
fn public_api() -> Router<AppState> {
    use routes::{mcp, oauth};
    let cors = CorsLayer::new()
        .allow_origin(tower_http::cors::Any)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, HeaderName::from_static("mcp-protocol-version")])
        .expose_headers([header::WWW_AUTHENTICATE]);
    Router::new()
        .route("/.well-known/oauth-authorization-server", get(oauth::server_metadata))
        .route("/.well-known/oauth-protected-resource", get(oauth::resource_metadata))
        .route("/.well-known/oauth-protected-resource/mcp", get(oauth::resource_metadata))
        .route("/oauth/authorize", get(oauth::authorize_page))
        .route("/oauth/register", post(oauth::register))
        .route("/oauth/token", post(oauth::token))
        .route("/oauth/revoke", post(oauth::revoke))
        .route("/mcp", post(mcp::handle).get(mcp::no_stream))
        .layer(axum::extract::DefaultBodyLimit::max(256 * 1024))
        .layer(cors)
}

/// Clé de signature des liens de fichiers, conservée dans DATA_DIR.
fn load_or_create_key(config: &Config) -> Vec<u8> {
    let path = config.data_dir.join("file-signing.key");
    if let Ok(bytes) = std::fs::read(&path) {
        if bytes.len() >= 32 {
            return bytes;
        }
    }
    let mut key = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    std::fs::write(&path, &key).expect("impossible d'écrire la clé de signature");
    key
}

async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("arrêt demandé");
}
