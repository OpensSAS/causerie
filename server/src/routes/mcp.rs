//! Serveur MCP (Model Context Protocol) : un assistant IA lit et écrit dans Causerie au nom
//! d'un utilisateur, uniquement dans les salons dont il est membre.
//!
//! Transport « Streamable HTTP » (réponses JSON simples, sans flux) : `POST /mcp`, JSON-RPC 2.0.
//! Authentification : jeton OAuth (voir `oauth.rs`), portée `read`, `write` et, pour un administrateur
//! qui l'a accordée, `admin` (réglages du serveur : modèles d'emails).

use axum::{
    body::{to_bytes, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use super::{account, mailtpl, messages, oauth, rooms, teams};
use crate::{
    auth::{AdminUser, AuthUser},
    error::{AppError, AppResult},
    model::rooms_for_user,
    state::AppState,
};

const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    let room = json!({ "type": "integer", "description": "Identifiant du salon (voir list_rooms)" });
    let kind = json!({ "type": "string", "description": "Identifiant du modèle (voir list_email_templates), ex. verify, reset, invite, digest" });
    let subject = json!({ "type": "string", "description": "Objet de l'email (200 caractères au plus)" });
    let html = json!({ "type": "string", "description": "Document HTML complet de l'email" });
    let text = json!({ "type": "string", "description": "Version texte brut de l'email" });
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
        {
            "name": "whoami",
            "title": "Qui suis-je",
            "description": "Indique le compte au nom duquel l'assistant agit (identifiant, nom, rôle) et les accès accordés.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "list_users",
            "title": "Lister les personnes",
            "description": "Annuaire : les personnes que l'utilisateur peut voir, avec leur identifiant numérique (userId), leur @identifiant, leur rôle et leur présence.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string", "description": "Filtrer par nom ou identifiant (facultatif)" },
            } },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "list_room_members",
            "title": "Membres d'un salon",
            "description": "Liste les membres d'un salon dont l'utilisateur fait partie.",
            "inputSchema": { "type": "object", "properties": { "roomId": room }, "required": ["roomId"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "browse_rooms",
            "title": "Parcourir les canaux publics",
            "description": "Liste tous les canaux publics, y compris ceux que l'utilisateur n'a pas rejoints (voir join_room).",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "list_teams",
            "title": "Lister les équipes",
            "description": "Liste les équipes (groupes de personnes, mentionnables par @identifiant) et dit lesquelles sont celles de l'utilisateur.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "send_direct_message",
            "title": "Écrire en message direct",
            "description": "Envoie un message direct à une ou plusieurs personnes (la conversation est créée si elle n'existe pas). Donnez leurs userId (voir list_users).",
            "inputSchema": { "type": "object", "properties": {
                "userIds": { "type": "array", "items": { "type": "integer" }, "minItems": 1, "description": "Destinataires (sans compter soi-même)" },
                "text": { "type": "string", "description": "Contenu du message" },
            }, "required": ["userIds", "text"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "edit_message",
            "title": "Modifier un message",
            "description": "Modifie un message de l'utilisateur.",
            "inputSchema": { "type": "object", "properties": {
                "messageId": { "type": "integer" },
                "text": { "type": "string", "description": "Nouveau contenu" },
            }, "required": ["messageId", "text"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "delete_message",
            "title": "Supprimer un message",
            "description": "Supprime un message de l'utilisateur (ou d'un salon qu'il modère). Définitif.",
            "inputSchema": { "type": "object", "properties": { "messageId": { "type": "integer" } }, "required": ["messageId"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": true },
        },
        {
            "name": "create_room",
            "title": "Créer un canal",
            "description": "Crée un canal public ou privé et y ajoute des personnes.",
            "inputSchema": { "type": "object", "properties": {
                "name": { "type": "string", "description": "Nom du canal (minuscules, chiffres, tirets)" },
                "topic": { "type": "string", "description": "Sujet (facultatif)" },
                "private": { "type": "boolean", "description": "Canal privé (public par défaut)" },
                "memberIds": { "type": "array", "items": { "type": "integer" }, "description": "Personnes à ajouter (facultatif)" },
            }, "required": ["name"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "join_room",
            "title": "Rejoindre un canal",
            "description": "Fait entrer l'utilisateur dans un canal public (voir browse_rooms).",
            "inputSchema": { "type": "object", "properties": { "roomId": room }, "required": ["roomId"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "add_room_member",
            "title": "Ajouter quelqu'un à un salon",
            "description": "Ajoute une personne à un salon dont l'utilisateur est membre.",
            "inputSchema": { "type": "object", "properties": { "roomId": room, "userId": { "type": "integer" } }, "required": ["roomId", "userId"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "mark_read",
            "title": "Marquer comme lu",
            "description": "Marque tous les messages d'un salon comme lus pour l'utilisateur.",
            "inputSchema": { "type": "object", "properties": { "roomId": room }, "required": ["roomId"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false },
        },
        {
            "name": "list_email_templates",
            "title": "Modèles d'emails : liste",
            "description": "Administration. Liste les modèles des emails envoyés par Causerie (confirmation d'adresse, mot de passe oublié, invitation, messages manqués…), leurs variables et s'ils ont été personnalisés.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "get_email_template",
            "title": "Modèles d'emails : lire",
            "description": "Administration. Donne l'objet, le HTML complet et la version texte d'un modèle d'email, avec ses variables ({{nom}}).",
            "inputSchema": { "type": "object", "properties": { "kind": kind }, "required": ["kind"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "preview_email_template",
            "title": "Modèles d'emails : aperçu",
            "description": "Administration. Rend un brouillon de modèle avec des valeurs d'exemple, sans rien enregistrer. Les champs omis reprennent le modèle en vigueur.",
            "inputSchema": { "type": "object", "properties": { "kind": kind, "subject": subject, "html": html, "text": text }, "required": ["kind"] },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "set_email_template",
            "title": "Modèles d'emails : enregistrer",
            "description": "Administration. Enregistre un modèle d'email : il sert dès le prochain envoi. Les champs omis gardent leur valeur. Le HTML et le texte doivent contenir {{lien}} (sauf pour le modèle « digest »).",
            "inputSchema": { "type": "object", "properties": { "kind": kind, "subject": subject, "html": html, "text": text }, "required": ["kind"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": true },
        },
        {
            "name": "reset_email_template",
            "title": "Modèles d'emails : rétablir",
            "description": "Administration. Remet un modèle d'email à sa version d'origine (la personnalisation est perdue).",
            "inputSchema": { "type": "object", "properties": { "kind": kind }, "required": ["kind"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": true },
        },
        {
            "name": "send_test_email",
            "title": "Modèles d'emails : envoyer un essai",
            "description": "Administration. Envoie à une adresse le modèle en vigueur, rempli avec des valeurs d'exemple.",
            "inputSchema": { "type": "object", "properties": {
                "kind": kind,
                "to": { "type": "string", "description": "Adresse du destinataire" },
            }, "required": ["kind", "to"] },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": true },
        },
    ])
}

/// Outils qui modifient quelque chose : portée `write` exigée.
const WRITE_TOOLS: [&str; 10] = [
    "post_message", "add_reaction", "send_direct_message", "edit_message", "delete_message", "create_room", "join_room",
    "add_room_member", "mark_read", "send_test_email",
];

/// Outils d'administration : portée `admin` exigée, et le compte doit être administrateur au moment de l'appel.
const ADMIN_TOOLS: [&str; 6] = [
    "list_email_templates", "get_email_template", "preview_email_template", "set_email_template", "reset_email_template",
    "send_test_email",
];

/// Outils d'administration qui modifient les réglages : `admin` suffit (pas besoin de `write`, qui porte sur les messages).
const ADMIN_WRITE: [&str; 2] = ["set_email_template", "reset_email_template"];

fn allowed(tool: &str, user: &AuthUser, scopes: &[String]) -> Result<(), &'static str> {
    let has = |s: &str| scopes.iter().any(|x| x == s);
    if ADMIN_TOOLS.contains(&tool) {
        if !user.is_admin() {
            return Err("Réservé aux administrateurs.");
        }
        if !has("admin") {
            return Err("Cet assistant n'a pas reçu l'accès « Administration » : reconnectez-le en cochant cette case.");
        }
    }
    if WRITE_TOOLS.contains(&tool) && !ADMIN_WRITE.contains(&tool) && !has("write") {
        return Err("Accès en lecture seule : cet assistant n'a pas été autorisé à écrire.");
    }
    Ok(())
}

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
                "Messagerie d'équipe Causerie, au nom de {} (@{}). Commencez par list_rooms. Accès : {}{}.",
                user.display_name, user.username,
                if scopes.iter().any(|s| s == "write") { "lecture et écriture" } else { "lecture seule" },
                if user.is_admin() && scopes.iter().any(|s| s == "admin") { ", administration (modèles d'emails)" } else { "" }
            ),
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let list: Vec<Value> = tools()
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|t| allowed(t["name"].as_str().unwrap_or(""), &user, &scopes).is_ok())
                .collect();
            Ok(json!({ "tools": list }))
        }
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or("");
            let args = req["params"]["arguments"].clone();
            if !tools().as_array().is_some_and(|l| l.iter().any(|t| t["name"] == name)) {
                Err((-32602, format!("Outil inconnu : {name}")))
            } else if let Err(why) = allowed(name, &user, &scopes) {
                Ok(tool_text(why, true))
            } else {
                Ok(match call(&state, &user, &scopes, name, &args).await {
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

fn text_arg<'a>(args: &'a Value, key: &str) -> AppResult<&'a str> {
    args[key].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| AppError::bad_request(format!("Paramètre « {key} » manquant")))
}

fn ids_arg(args: &Value, key: &str) -> Vec<i64> {
    args[key].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
}

fn user_line(u: &Value) -> String {
    let mut s = format!("userId={} · {} (@{})", u["id"], u["displayName"].as_str().unwrap_or("?"), u["username"].as_str().unwrap_or("?"));
    match u["role"].as_str() {
        Some("admin") => s.push_str(" · administrateur"),
        Some("guest") => s.push_str(" · invité"),
        _ => {}
    }
    if u["bot"].as_bool() == Some(true) {
        s.push_str(" · bot");
    }
    if let Some(job) = u["jobTitle"].as_str().filter(|j| !j.is_empty()) {
        s.push_str(&format!(" · {job}"));
    }
    if u["online"].as_bool() == Some(true) {
        s.push_str(" · en ligne");
    }
    if let Some(role) = u["memberRole"].as_str().filter(|r| *r != "member") {
        s.push_str(&format!(" · {role} du salon"));
    }
    s
}

/// Modèle d'email en vigueur (personnalisé ou d'origine), tel que renvoyé par l'administration.
async fn template(state: &AppState, user: &AuthUser, kind: &str) -> AppResult<Value> {
    let Json(v) = mailtpl::list(State(state.clone()), AdminUser(user.clone())).await?;
    v["templates"]
        .as_array()
        .and_then(|l| l.iter().find(|t| t["kind"] == kind).cloned())
        .ok_or_else(|| AppError::not_found(format!("Modèle d'email inconnu : {kind} (voir list_email_templates)")))
}

/// Brouillon : les champs donnés, complétés par le modèle en vigueur.
async fn draft(state: &AppState, user: &AuthUser, args: &Value) -> AppResult<(String, Value)> {
    let kind = text_arg(args, "kind")?.to_string();
    let current = template(state, user, &kind).await?;
    let pick = |key: &str| args[key].as_str().filter(|v| !v.trim().is_empty()).or(current[key].as_str()).unwrap_or("").to_string();
    Ok((kind, json!({ "subject": pick("subject"), "html": pick("html"), "text": pick("text") })))
}

async fn call(state: &AppState, user: &AuthUser, scopes: &[String], name: &str, args: &Value) -> AppResult<String> {
    let st = || State(state.clone());
    let admin = || AdminUser(user.clone());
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
        "whoami" => Ok(format!(
            "userId={} · {} (@{}) · rôle : {} · accès accordés : {}",
            user.id, user.display_name, user.username, user.role, scopes.join(", ")
        )),
        "list_users" => {
            let Json(v) = account::list_users(st(), user.clone()).await?;
            let q = args["query"].as_str().unwrap_or("").trim().to_lowercase();
            let lines: Vec<String> = v["users"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter(|u| {
                    q.is_empty()
                        || u["displayName"].as_str().is_some_and(|n| n.to_lowercase().contains(&q))
                        || u["username"].as_str().is_some_and(|n| n.to_lowercase().contains(&q))
                })
                .map(user_line)
                .collect();
            Ok(if lines.is_empty() { "Personne.".into() } else { lines.join("\n") })
        }
        "list_room_members" => {
            let Json(v) = rooms::members(st(), user.clone(), Path(int(args, "roomId")?)).await?;
            let lines: Vec<String> = v["members"].as_array().cloned().unwrap_or_default().iter().map(user_line).collect();
            Ok(if lines.is_empty() { "Aucun membre.".into() } else { lines.join("\n") })
        }
        "browse_rooms" => {
            let Json(v) = rooms::browse(st(), user.clone()).await?;
            let lines: Vec<String> = v["rooms"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|r| {
                    let mut s = format!("roomId={} · {} · {} membre(s)", r["id"], r["name"].as_str().unwrap_or("?"), r["memberCount"]);
                    if r["joined"].as_bool() == Some(true) {
                        s.push_str(" · déjà membre");
                    }
                    if let Some(topic) = r["topic"].as_str().filter(|t| !t.is_empty()) {
                        s.push_str(&format!(" · {topic}"));
                    }
                    s
                })
                .collect();
            Ok(if lines.is_empty() { "Aucun canal public visible.".into() } else { lines.join("\n") })
        }
        "list_teams" => {
            let Json(v) = teams::list(st(), user.clone()).await?;
            let lines: Vec<String> = v["teams"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|t| {
                    let mut s = format!("teamId={} · {}", t["id"], t["name"].as_str().unwrap_or("?"));
                    if let Some(h) = t["handle"].as_str().filter(|h| !h.is_empty()) {
                        s.push_str(&format!(" (@{h})"));
                    }
                    s.push_str(&format!(" · {} membre(s)", t["memberCount"]));
                    if t["mine"].as_bool() == Some(true) {
                        s.push_str(" · j'en fais partie");
                    }
                    s
                })
                .collect();
            Ok(if lines.is_empty() { "Aucune équipe.".into() } else { lines.join("\n") })
        }
        "send_direct_message" => {
            let text = text_arg(args, "text")?;
            let ids = ids_arg(args, "userIds");
            if ids.is_empty() {
                return Err(AppError::bad_request("Paramètre « userIds » manquant"));
            }
            let Json(v) = rooms::open_dm(st(), user.clone(), Bytes::from(json!({ "userIds": ids }).to_string())).await?;
            let room_id = v["room"]["id"].as_i64().ok_or_else(|| AppError::internal("conversation sans identifiant"))?;
            let resp = messages::create(st(), user.clone(), Path(room_id), Bytes::from(json!({ "body": text }).to_string())).await?;
            let m = json_of(resp).await?;
            Ok(format!("Message direct envoyé (#{}) dans roomId={room_id}.", m["message"]["id"]))
        }
        "edit_message" => {
            let id = int(args, "messageId")?;
            let body = json!({ "body": text_arg(args, "text")? }).to_string();
            let _ = messages::edit(st(), user.clone(), Path(id), Bytes::from(body)).await?;
            Ok(format!("Message #{id} modifié."))
        }
        "delete_message" => {
            let id = int(args, "messageId")?;
            let _ = messages::remove(st(), user.clone(), Path(id)).await?;
            Ok(format!("Message #{id} supprimé."))
        }
        "create_room" => {
            let body = json!({
                "name": text_arg(args, "name")?,
                "topic": args["topic"].as_str().unwrap_or(""),
                "type": if args["private"].as_bool() == Some(true) { "private" } else { "public" },
                "memberIds": ids_arg(args, "memberIds"),
            })
            .to_string();
            let v = json_of(rooms::create(st(), user.clone(), Bytes::from(body)).await?).await?;
            Ok(format!("Canal « {} » créé (roomId={}).", v["room"]["name"].as_str().unwrap_or("?"), v["room"]["id"]))
        }
        "join_room" => {
            let id = int(args, "roomId")?;
            let _ = rooms::join(st(), user.clone(), Path(id)).await?;
            Ok(format!("Canal rejoint (roomId={id})."))
        }
        "add_room_member" => {
            let id = int(args, "roomId")?;
            let body = json!({ "userId": int(args, "userId")? }).to_string();
            let _ = rooms::add_member_route(st(), user.clone(), Path(id), Bytes::from(body)).await?;
            Ok("Personne ajoutée au salon.".into())
        }
        "mark_read" => {
            let id = int(args, "roomId")?;
            let _ = rooms::mark_read(st(), user.clone(), Path(id), Bytes::from("{}")).await?;
            Ok("Salon marqué comme lu.".into())
        }
        "list_email_templates" => {
            let Json(v) = mailtpl::list(st(), admin()).await?;
            let lines: Vec<String> = v["templates"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|t| {
                    let vars: Vec<String> =
                        t["variables"].as_array().map(|l| l.iter().map(|x| format!("{{{{{}}}}}", x["name"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                    format!(
                        "kind={} · {} · {} · {}\n  Objet : {}\n  Variables : {}",
                        t["kind"].as_str().unwrap_or("?"),
                        t["label"].as_str().unwrap_or(""),
                        if t["custom"].as_bool() == Some(true) { "personnalisé" } else { "d'origine" },
                        t["description"].as_str().unwrap_or(""),
                        t["subject"].as_str().unwrap_or(""),
                        vars.join(", "),
                    )
                })
                .collect();
            Ok(lines.join("\n\n"))
        }
        "get_email_template" => {
            let t = template(state, user, text_arg(args, "kind")?).await?;
            let vars: Vec<String> = t["variables"]
                .as_array()
                .map(|l| l.iter().map(|x| format!("{{{{{}}}}} : {}", x["name"].as_str().unwrap_or(""), x["description"].as_str().unwrap_or(""))).collect())
                .unwrap_or_default();
            Ok(format!(
                "Modèle « {} » ({}), {}.\n\nVariables :\n{}\n\nObjet :\n{}\n\nVersion texte :\n{}\n\nHTML :\n{}",
                t["label"].as_str().unwrap_or(""),
                t["kind"].as_str().unwrap_or(""),
                if t["custom"].as_bool() == Some(true) { "personnalisé" } else { "version d'origine" },
                vars.join("\n"),
                t["subject"].as_str().unwrap_or(""),
                t["text"].as_str().unwrap_or(""),
                t["html"].as_str().unwrap_or(""),
            ))
        }
        "preview_email_template" => {
            let (kind, d) = draft(state, user, args).await?;
            let Json(v) = mailtpl::preview(st(), admin(), Path(kind), Bytes::from(d.to_string())).await?;
            Ok(format!(
                "Aperçu avec des valeurs d'exemple (rien n'est enregistré).\n\nObjet :\n{}\n\nVersion texte :\n{}\n\nHTML :\n{}",
                v["subject"].as_str().unwrap_or(""),
                v["text"].as_str().unwrap_or(""),
                v["html"].as_str().unwrap_or(""),
            ))
        }
        "set_email_template" => {
            let (kind, d) = draft(state, user, args).await?;
            let _ = mailtpl::save(st(), admin(), Path(kind.clone()), Bytes::from(d.to_string())).await?;
            super::audit::log(state, user.id, "mail.template_mcp", &kind, json!({})).await;
            Ok(format!("Modèle « {kind} » enregistré : il sert dès le prochain envoi."))
        }
        "reset_email_template" => {
            let kind = text_arg(args, "kind")?.to_string();
            template(state, user, &kind).await?;
            let _ = mailtpl::reset(st(), admin(), Path(kind.clone())).await?;
            super::audit::log(state, user.id, "mail.template_mcp", &kind, json!({ "reset": true })).await;
            Ok(format!("Modèle « {kind} » remis à sa version d'origine."))
        }
        "send_test_email" => {
            let (kind, mut d) = draft(state, user, &json!({ "kind": args["kind"] })).await?;
            d["to"] = json!(text_arg(args, "to")?);
            let _ = mailtpl::test(st(), admin(), Path(kind.clone()), Bytes::from(d.to_string())).await?;
            Ok(format!("Email d'essai du modèle « {kind} » envoyé à {}.", d["to"].as_str().unwrap_or("")))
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
