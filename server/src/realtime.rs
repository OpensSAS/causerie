//! Temps réel : une connexion WebSocket par onglet / application ouverte.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{header, HeaderMap},
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, RwLock};

use crate::{
    auth::{cookie_token, origin_allowed, user_from_token, AuthUser},
    state::AppState,
};

struct Conn {
    token: String,
    tx: mpsc::UnboundedSender<Message>,
    /// La fenêtre signale une inactivité prolongée.
    idle: bool,
    /// Compte invité : ne reçoit pas l'annuaire (profils de tout le monde).
    guest: bool,
}

#[derive(Default)]
pub struct Hub {
    /// user_id -> (id de connexion -> connexion)
    conns: RwLock<HashMap<i64, HashMap<u64, Conn>>>,
    next_id: AtomicU64,
}

impl Hub {
    pub async fn is_online(&self, user_id: i64) -> bool {
        self.conns.read().await.contains_key(&user_id)
    }

    /// Au moins une fenêtre ouverte et active.
    pub async fn is_active(&self, user_id: i64) -> bool {
        self.conns.read().await.get(&user_id).is_some_and(|set| set.values().any(|c| !c.idle))
    }

    /// Change l'état d'inactivité d'une connexion ; vrai si l'utilisateur passe d'actif à inactif ou l'inverse.
    async fn set_idle(&self, user_id: i64, conn_id: u64, idle: bool) -> bool {
        let mut conns = self.conns.write().await;
        let Some(set) = conns.get_mut(&user_id) else { return false };
        let before = set.values().any(|c| !c.idle);
        if let Some(c) = set.get_mut(&conn_id) {
            c.idle = idle;
        }
        before != set.values().any(|c| !c.idle)
    }

    pub async fn send_to_user(&self, user_id: i64, event: &Value) {
        let text = event.to_string();
        if let Some(set) = self.conns.read().await.get(&user_id) {
            for c in set.values() {
                let _ = c.tx.send(Message::Text(text.clone().into()));
            }
        }
    }

    pub async fn send_to_users(&self, user_ids: &[i64], event: &Value) {
        let text = event.to_string();
        let conns = self.conns.read().await;
        for uid in user_ids {
            if let Some(set) = conns.get(uid) {
                for c in set.values() {
                    let _ = c.tx.send(Message::Text(text.clone().into()));
                }
            }
        }
    }

    pub async fn broadcast(&self, event: &Value) {
        let text = event.to_string();
        // Profil modifié : pas envoyé aux invités, sauf le leur (ils ne voient que les personnes de leurs canaux).
        let profile_of = (event["type"] == "user.updated").then(|| event["user"]["id"].as_i64()).flatten();
        for (uid, set) in self.conns.read().await.iter() {
            for c in set.values() {
                if c.guest && profile_of.is_some_and(|p| p != *uid) {
                    continue;
                }
                let _ = c.tx.send(Message::Text(text.clone().into()));
            }
        }
    }

    /// Ferme toutes les connexions d'un utilisateur (compte désactivé, mot de passe changé).
    pub async fn disconnect_user(&self, user_id: i64) {
        if let Some(set) = self.conns.read().await.get(&user_id) {
            for c in set.values() {
                let _ = c.tx.send(close_frame());
            }
        }
    }

    /// Ferme les connexions d'une personne, sauf celles de la session `keep`.
    pub async fn disconnect_user_except(&self, user_id: i64, keep: Option<&str>) {
        if let Some(set) = self.conns.read().await.get(&user_id) {
            for c in set.values().filter(|c| keep != Some(c.token.as_str())) {
                let _ = c.tx.send(close_frame());
            }
        }
    }

    /// Ferme les connexions ouvertes avec une session (déconnexion).
    pub async fn disconnect_session(&self, token: &str) {
        for set in self.conns.read().await.values() {
            for c in set.values().filter(|c| c.token == token) {
                let _ = c.tx.send(close_frame());
            }
        }
    }

    async fn add(&self, user_id: i64, token: String, guest: bool, tx: mpsc::UnboundedSender<Message>) -> (u64, bool) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut conns = self.conns.write().await;
        let first = !conns.contains_key(&user_id);
        conns.entry(user_id).or_default().insert(id, Conn { token, tx, idle: false, guest });
        (id, first)
    }

    async fn remove(&self, user_id: i64, conn_id: u64) -> bool {
        let mut conns = self.conns.write().await;
        if let Some(set) = conns.get_mut(&user_id) {
            set.remove(&conn_id);
            if set.is_empty() {
                conns.remove(&user_id);
                return true;
            }
        }
        false
    }
}

fn close_frame() -> Message {
    Message::Close(Some(axum::extract::ws::CloseFrame { code: 4001, reason: "session terminée".into() }))
}

/// Prévient tout le monde de la présence d'un utilisateur (connexion, inactivité, statut).
pub async fn broadcast_presence(state: &AppState, user_id: i64) {
    let status: String = sqlx::query_scalar("SELECT status FROM users WHERE id = ?")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let event = json!({
        "type": "presence",
        "userId": user_id,
        "online": state.hub.is_online(user_id).await,
        "presence": crate::model::presence(state, user_id, &status).await,
    });
    state.hub.broadcast(&event).await;
}

pub async fn room_member_ids(state: &AppState, room_id: i64) -> Vec<i64> {
    sqlx::query_scalar("SELECT user_id FROM room_members WHERE room_id = ?")
        .bind(room_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
}

pub async fn send_to_room(state: &AppState, room_id: i64, event: &Value, except: Option<i64>) {
    let ids: Vec<i64> = room_member_ids(state, room_id).await.into_iter().filter(|id| Some(*id) != except).collect();
    state.hub.send_to_users(&ids, event).await;
}

/// GET /ws
///
/// Authentification : cookie de session (navigateur, même origine) ou, pour les
/// applications, un premier message `{"type":"auth","token":"..."}`.
pub async fn ws_handler(State(state): State<AppState>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|o| origin_allowed(&state, &headers, o))
        .unwrap_or(true); // clients natifs sans en-tête Origin
    // Le cookie n'est accepté que depuis le site lui-même (protection contre le détournement de WebSocket).
    let cookie_user = if origin_ok {
        match cookie_token(&headers) {
            Some(t) => user_from_token(&state, &t).await.ok().flatten(),
            None => None,
        }
    } else {
        None
    };
    ws.max_message_size(64 * 1024).on_upgrade(move |socket| run(socket, state, cookie_user))
}

async fn run(mut socket: WebSocket, state: AppState, cookie_user: Option<AuthUser>) {
    let user = match cookie_user {
        Some(u) => u,
        None => match authenticate(&mut socket, &state).await {
            Some(u) => u,
            None => {
                let _ = socket.send(close_frame()).await;
                return;
            }
        },
    };
    let _ = socket.send(Message::Text(json!({ "type": "ready" }).to_string().into())).await;

    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let (conn_id, first) = state.hub.add(user.id, user.token.clone(), user.is_guest(), tx).await;
    if first {
        broadcast_presence(&state, user.id).await;
    }

    // Écriture : messages du hub + ping régulier pour détecter les connexions mortes.
    let (check_state, check_user) = (state.clone(), user.clone());
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(30));
        // Chaque minute : la session vaut-elle toujours (invité expiré, compte désactivé, session retirée) ?
        let mut check = tokio::time::interval(Duration::from_secs(60));
        loop {
            tokio::select! {
                _ = check.tick() => {
                    if !crate::auth::still_valid(&check_state, &check_user).await {
                        let _ = sink.send(close_frame()).await;
                        break;
                    }
                }
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    let closing = matches!(msg, Message::Close(_));
                    if sink.send(msg).await.is_err() || closing { break; }
                }
                _ = ping.tick() => {
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break; }
                }
            }
        }
    });

    // Lecture : seuls les indicateurs « en train d'écrire » viennent du client.
    loop {
        let next = tokio::time::timeout(Duration::from_secs(90), stream.next()).await;
        let msg = match next {
            Ok(Some(Ok(m))) => m,
            _ => break, // fin, erreur ou silence prolongé
        };
        match msg {
            Message::Text(text) => handle_client_message(&state, &user, conn_id, &text).await,
            Message::Close(_) => break,
            _ => {}
        }
        if writer.is_finished() {
            break;
        }
    }

    writer.abort();
    // Dernière fenêtre fermée (hors ligne) ou fenêtre active fermée (peut-être absent).
    let _ = state.hub.remove(user.id, conn_id).await;
    broadcast_presence(&state, user.id).await;
}

async fn authenticate(socket: &mut WebSocket, state: &AppState) -> Option<AuthUser> {
    let first = tokio::time::timeout(Duration::from_secs(10), socket.recv()).await.ok()??.ok()?;
    let Message::Text(text) = first else { return None };
    let v: Value = serde_json::from_str(&text).ok()?;
    if v.get("type")?.as_str()? != "auth" {
        return None;
    }
    let token = v.get("token")?.as_str()?;
    user_from_token(state, token).await.ok().flatten()
}

async fn handle_client_message(state: &AppState, user: &AuthUser, conn_id: u64, text: &str) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    match v.get("type").and_then(Value::as_str) {
        Some("typing") => {}
        Some("idle") => {
            let idle = v.get("idle").and_then(Value::as_bool).unwrap_or(false);
            if state.hub.set_idle(user.id, conn_id, idle).await {
                broadcast_presence(state, user.id).await;
            }
            return;
        }
        _ => return,
    }
    let Some(room_id) = v.get("roomId").and_then(Value::as_i64) else { return };
    let parent_id = v.get("parentId").and_then(Value::as_i64);
    let member: Option<i64> = sqlx::query_scalar("SELECT user_id FROM room_members WHERE room_id = ? AND user_id = ?")
        .bind(room_id)
        .bind(user.id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    if member.is_none() {
        return;
    }
    let event = json!({
        "type": "typing", "roomId": room_id, "parentId": parent_id,
        "userId": user.id, "displayName": user.display_name,
    });
    send_to_room(state, room_id, &event, Some(user.id)).await;
}
