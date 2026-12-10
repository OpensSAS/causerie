//! Serveur MCP (Model Context Protocol) : un assistant IA lit et écrit dans Causerie au nom
//! d'un utilisateur, uniquement dans les salons dont il est membre.
//!
//! Transport « Streamable HTTP » (réponses JSON simples, sans flux) : `POST /mcp`, JSON-RPC 2.0.
//! Authentification : jeton OAuth (voir `oauth.rs`), portée `read` ou `read write`.

use axum::{
    body::{to_bytes, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use super::{messages, oauth};
use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    model::rooms_for_user,
    state::AppState,
};

const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    let room = json!({ "type": "integer", "description": "Identifiant du salon (voir list_rooms)" });
    json!([
        {
            "name": "list_rooms",
            "title": "Lister mes salons",
            "description": "Liste les salons, groupes et messages directs de l'utilisateur, avec le nombre de messages non lus.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "read_messages",
            "title": "Lire un salon",
            "description": "Lit les derniers messages d'un salon (du plus ancien au plus récent). Les réponses en fil sont signalées ; lisez-les avec read_thread.",
            "inputSchema": { "type": "object", "properties": {
                "roomId": room,
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Nombre de messages (30 par défaut)" },
                "before": { "type": "integer", "description": "Lire les messages antérieurs à cet identifiant de message" },
            }, "required": ["roomId"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "read_thread",
            "title": "Lire un fil",
            "description": "Lit un fil de discussion : le message d'origine et toutes ses réponses.",
            "inputSchema": { "type": "object", "properties": {
                "messageId": { "type": "integer", "description": "Identifiant du message d'origine du fil" },
            }, "required": ["messageId"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "search_messages",
            "title": "Rechercher",
            "description": "Recherche des messages par mots dans les salons de l'utilisateur.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string", "description": "Mots à chercher" },
                "roomId": { "type": "integer", "description": "Limiter à un salon (facultatif)" },
            }, "required": ["query"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "post_message",
            "title": "Publier un message",
            "description": "Publie un message au nom de l'utilisateur dans un salon, ou en réponse dans un fil. Mise en forme Markdown possible (**gras**, *italique*, `code`, listes).",
            "inputSchema": { "type": "object", "properties": {
                "roomId": room,
                "text": { "type": "string", "description": "Contenu du message" },
                "threadId": { "type": "integer", "description": "Répondre dans le fil de ce message (facultatif)" },
            }, "required": ["roomId", "text"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "add_reaction",
            "title": "Réagir",
            "description": "Ajoute (ou retire, si elle existe déjà) une réaction emoji de l'utilisateur sur un message.",
            "inputSchema": { "type": "object", "properties": {
                "messageId": { "type": "integer" },
                "emoji": { "type": "string", "description": "Un emoji, ex. 👍" },
            }, "required": ["messageId", "emoji"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
    ])
}

const WRITE_TOOLS: [&str; 2] = ["post_message", "add_reaction"];

/// POST /mcp
pub async fn handle(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let (user, scopes) = match oauth::bearer(&state, &headers).await {
        Ok(Some(v)) => v,
        _ => return oauth::unauthorized(&state, &headers),
    };
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return Json(rpc_error(Value::Null, -32700, "JSON invalide")).into_response();
    };
    // Les lots (tableaux) ne font plus partie du protocole depuis 2025-06-18.
    let Some(method) = req["method"].as_str() else {
        return Json(rpc_error(req["id"].clone(), -32600, "Requête invalide")).into_response();
    };
    let id = req.get("id").cloned();
    let Some(id) = id else {
        // Notification (ex. notifications/initialized) : pas de réponse.
        return StatusCode::ACCEPTED.into_response();
    };
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": req["params"]["protocolVersion"].as_str().filter(|v| ["2025-03-26", "2025-06-18"].contains(v)).unwrap_or(PROTOCOL),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "causerie", "title": "Causerie", "version": env!("CARGO_PKG_VERSION") },
            "instructions": format!(
                "Messagerie d'équipe Causerie, au nom de {} (@{}). Commencez par list_rooms. Accès : {}.",
                user.display_name, user.username,
                if scopes.iter().any(|s| s == "write") { "lecture et écriture" } else { "lecture seule" }
            ),
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let can_write = scopes.iter().any(|s| s == "write");
            let list: Vec<Value> = tools()
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|t| can_write || !WRITE_TOOLS.contains(&t["name"].as_str().unwrap_or("")))
                .collect();
            Ok(json!({ "tools": list }))
        }
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or("");
            let args = req["params"]["arguments"].clone();
            if !tools().as_array().is_some_and(|l| l.iter().any(|t| t["name"] == name)) {
                Err((-32602, format!("Outil inconnu : {name}")))
            } else if WRITE_TOOLS.contains(&name) && !scopes.iter().any(|s| s == "write") {
                Ok(tool_text("Accès en lecture seule : cet assistant n'a pas été autorisé à écrire.", true))
            } else {
                Ok(match call(&state, &user, name, &args).await {
                    Ok(text) => tool_text(&text, false),
                    Err(e) => tool_text(&e.message, true),
                })
            }
        }
        _ => Err((-32601, format!("Méthode inconnue : {method}"))),
    };
    let reply = match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, msg)) => rpc_error(id, code, &msg),
    };
    Json(reply).into_response()
}

/// GET /mcp : pas de flux d'événements serveur.
pub async fn no_stream() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_text(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn int(args: &Value, key: &str) -> AppResult<i64> {
    args[key]
        .as_i64()
        .or_else(|| args[key].as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| AppError::bad_request(format!("Paramètre « {key} » manquant")))
}

fn date(ms: i64) -> String {
    // Date UTC lisible, sans dépendance : AAAA-MM-JJ HH:MM.
    let secs = ms / 1000;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", rem / 3600, rem % 3600 / 60)
}

fn format_message(m: &Value) -> String {
    let user = &m["user"];
    let who = if user["bot"].as_bool() == Some(true) {
        format!("{} [bot]", user["displayName"].as_str().unwrap_or("?"))
    } else {
        format!("{} (@{})", user["displayName"].as_str().unwrap_or("?"), user["username"].as_str().unwrap_or("?"))
    };
    let mut line = format!("[#{}] {} — {}", m["id"], date(m["createdAt"].as_i64().unwrap_or(0)), who);
    if m["editedAt"].as_i64().is_some() {
        line.push_str(" (modifié)");
    }
    line.push_str(" :\n");
    line.push_str(m["body"].as_str().unwrap_or(""));
    if let Some(files) = m["attachments"].as_array().filter(|a| !a.is_empty()) {
        let names: Vec<&str> = files.iter().filter_map(|f| f["name"].as_str()).collect();
        line.push_str(&format!("\n  Fichiers joints : {}", names.join(", ")));
    }
    if let Some(reactions) = m["reactions"].as_array().filter(|a| !a.is_empty()) {
        let list: Vec<String> = reactions
            .iter()
            .map(|r| format!("{} ×{}", r["emoji"].as_str().unwrap_or(""), r["userIds"].as_array().map_or(0, Vec::len)))
            .collect();
        line.push_str(&format!("\n  Réactions : {}", list.join(", ")));
    }
    let replies = m["thread"]["replyCount"].as_i64().or_else(|| m["thread"]["count"].as_i64()).unwrap_or(0);
    if replies > 0 {
        line.push_str(&format!("\n  ↳ fil de {replies} réponse(s) : read_thread messageId={}", m["id"]));
    }
    line
}

async fn json_of(resp: Response) -> AppResult<Value> {
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.map_err(AppError::internal)?;
    serde_json::from_slice(&bytes).map_err(AppError::internal)
}

async fn call(state: &AppState, user: &AuthUser, name: &str, args: &Value) -> AppResult<String> {
    let st = || State(state.clone());
    match name {
        "list_rooms" => {
            let list = rooms_for_user(state, user.id).await?;
            if list.is_empty() {
                return Ok("Aucun salon.".into());
            }
            let lines: Vec<String> = list
                .iter()
                .map(|r| {
                    let kind = match r["type"].as_str() {
                        Some("public") => "canal public",
                        Some("private") => "canal privé",
                        Some("dm") => "message direct",
                        Some("group") => "groupe",
                        Some(other) => other,
                        None => "?",
                    };
                    let mut s = format!("roomId={} · {} · {}", r["id"], r["name"].as_str().unwrap_or("?"), kind);
                    let unread = r["unread"].as_i64().unwrap_or(0);
                    if unread > 0 {
                        s.push_str(&format!(" · {unread} non lu(s)"));
                    }
                    if r["archived"].as_bool() == Some(true) {
                        s.push_str(" · archivé");
                    }
                    if r["readOnly"].as_bool() == Some(true) {
                        s.push_str(" · lecture seule");
                    }
                    s
                })
                .collect();
            Ok(lines.join("\n"))
        }
        "read_messages" => {
            let room_id = int(args, "roomId")?;
            let limit = args["limit"].as_i64().unwrap_or(30).clamp(1, 100);
            let q = serde_json::from_value(json!({ "limit": limit, "before": args["before"].as_i64() })).map_err(AppError::internal)?;
            let Json(v) = messages::list(st(), user.clone(), Path(room_id), Query(q)).await?;
            let list = v["messages"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                return Ok("Aucun message.".into());
            }
            let mut out: Vec<String> = list.iter().map(format_message).collect();
            if v["hasMore"].as_bool() == Some(true) {
                out.insert(0, format!("(messages plus anciens : before={})", list[0]["id"]));
            }
            Ok(out.join("\n\n"))
        }
        "read_thread" => {
            let id = int(args, "messageId")?;
            let Json(v) = messages::thread(st(), user.clone(), Path(id)).await?;
            let mut out = vec![format!("Message d'origine :\n{}", format_message(&v["root"]))];
            let replies = v["replies"].as_array().cloned().unwrap_or_default();
            if replies.is_empty() {
                out.push("Aucune réponse.".into());
            } else {
                out.push(format!("{} réponse(s) :", replies.len()));
                out.extend(replies.iter().map(format_message));
            }
            Ok(out.join("\n\n"))
        }
        "search_messages" => {
            let query = args["query"].as_str().unwrap_or("").to_string();
            let q = serde_json::from_value(json!({ "q": query, "roomId": args["roomId"].as_i64() })).map_err(AppError::internal)?;
            let Json(v) = messages::search(st(), user.clone(), Query(q)).await?;
            let list = v["results"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                return Ok("Aucun résultat.".into());
            }
            Ok(list
                .iter()
                .map(|m| format!("roomId={} · {}", m["roomId"], format_message(m)))
                .collect::<Vec<_>>()
                .join("\n\n"))
        }
        "post_message" => {
            let room_id = int(args, "roomId")?;
            let text = args["text"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                return Err(AppError::bad_request("Message vide"));
            }
            let body = json!({ "body": text, "parentId": args["threadId"].as_i64() }).to_string();
            let resp = messages::create(st(), user.clone(), Path(room_id), Bytes::from(body)).await?;
            let v = json_of(resp).await?;
            Ok(format!("Message publié (#{}).", v["message"]["id"]))
        }
        "add_reaction" => {
            let id = int(args, "messageId")?;
            let body = json!({ "emoji": args["emoji"].as_str().unwrap_or("") }).to_string();
            let Json(v) = messages::react(st(), user.clone(), Path(id), Bytes::from(body)).await?;
            let emoji = args["emoji"].as_str().unwrap_or("");
            let mine = v["message"]["reactions"]
                .as_array()
                .is_some_and(|l| l.iter().any(|r| r["emoji"] == emoji && r["userIds"].as_array().is_some_and(|u| u.contains(&json!(user.id)))));
            Ok(if mine { format!("Réaction {emoji} ajoutée.") } else { format!("Réaction {emoji} retirée.") })
        }
        _ => Err(AppError::bad_request("Outil inconnu")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
        assert_eq!(date(1_765_290_000_000), "2025-12-09 14:20 UTC");
    }
}
