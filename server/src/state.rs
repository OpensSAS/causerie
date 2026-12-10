use std::sync::Arc;

use sqlx::MySqlPool;

use crate::{config::Config, limits::Limits, realtime::Hub};

#[derive(Clone)]
pub struct AppState {
    pub db: MySqlPool,
    pub config: Arc<Config>,
    pub hub: Arc<Hub>,
    /// Clé de signature des liens de fichiers.
    pub file_key: Arc<Vec<u8>>,
    /// Limites de débit (tentatives de connexion…).
    pub limits: Arc<Limits>,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
