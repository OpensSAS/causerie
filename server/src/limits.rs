//! Limites de débit en mémoire : tentatives de connexion, inscriptions, demandes de réinitialisation.
//!
//! Chaque clé (« login:ip:1.2.3.4 », « login:user:alice »…) compte ses essais dans une fenêtre de temps.
//! Les compteurs repartent de zéro au redémarrage du serveur : c'est voulu, la limite sert à freiner
//! un robot, pas à punir durablement.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Mutex,
};

use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::request::Parts,
};

use crate::{
    error::{AppError, AppResult},
    state::{now_ms, AppState},
};

pub const MINUTE: i64 = 60_000;
pub const HOUR: i64 = 60 * MINUTE;

#[derive(Default)]
pub struct Limits {
    /// clé → (nombre d'essais, début de la fenêtre en ms)
    hits: Mutex<HashMap<String, (u32, i64)>>,
}

impl Limits {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<String, (u32, i64)>) -> T) -> T {
        let mut map = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut map)
    }

    /// La clé a-t-elle atteint `max` essais dans la fenêtre en cours ?
    pub fn blocked(&self, key: &str, max: u32, window: i64) -> bool {
        let now = now_ms();
        self.with(|m| m.get(key).is_some_and(|(n, start)| now - start < window && *n >= max))
    }

    /// Compte un essai (un échec de connexion par exemple).
    pub fn hit(&self, key: &str, window: i64) {
        let now = now_ms();
        self.with(|m| {
            // Ménage quand la table grossit : on oublie les fenêtres de plus d'une heure.
            if m.len() > 20_000 {
                m.retain(|_, (_, start)| now - *start < HOUR);
            }
            let e = m.entry(key.to_string()).or_insert((0, now));
            if now - e.1 >= window {
                *e = (0, now);
            }
            e.0 += 1;
        });
    }

    /// Compte un essai et refuse (429) au-delà de `max` dans la fenêtre.
    pub fn take(&self, key: &str, max: u32, window: i64) -> AppResult<()> {
        if self.blocked(key, max, window) {
            return Err(too_many());
        }
        self.hit(key, window);
        Ok(())
    }

    pub fn clear(&self, key: &str) {
        self.with(|m| m.remove(key));
    }
}

pub fn too_many() -> AppError {
    AppError::too_many_requests("Trop de tentatives : réessayez dans quelques minutes")
}

/// Adresse du client. Derrière un proxy local ou privé (Coolify, nginx…), c'est la dernière
/// adresse de X-Forwarded-For, celle ajoutée par ce proxy ; sinon l'adresse de la connexion.
/// Un client direct ne peut donc pas se faire passer pour une autre adresse.
pub struct ClientIp(pub String);

fn is_proxy(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private(),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || v.to_ipv4_mapped().is_some_and(|m| m.is_loopback() || m.is_private()),
    }
}

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &AppState) -> Result<Self, Self::Rejection> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        let forwarded = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse::<IpAddr>().ok());
        let ip = match (peer, forwarded) {
            (Some(p), Some(f)) if is_proxy(p) => f,
            (Some(p), _) => p,
            (None, f) => f.unwrap_or(IpAddr::from([0, 0, 0, 0])),
        };
        Ok(ClientIp(ip.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bloque_apres_le_maximum() {
        let l = Limits::default();
        for _ in 0..3 {
            assert!(l.take("k", 3, MINUTE).is_ok());
        }
        assert!(l.take("k", 3, MINUTE).is_err());
        assert!(l.take("autre", 3, MINUTE).is_ok());
        l.clear("k");
        assert!(l.take("k", 3, MINUTE).is_ok());
    }

    #[test]
    fn la_fenetre_expire() {
        let l = Limits::default();
        l.hit("k", MINUTE);
        // Fenêtre de 0 ms : toujours expirée, donc jamais bloquée.
        assert!(!l.blocked("k", 1, 0));
        assert!(l.blocked("k", 1, MINUTE));
    }
}
