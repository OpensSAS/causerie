//! Envoi d'emails, au choix de l'administrateur :
//! - SMTP : n'importe quel hébergeur de messagerie (OVH, Brevo, Microsoft 365, Gmail…) ;
//! - Microsoft 365 par l'API Graph : application Entra avec la permission « Mail.Send » ;
//! - Gmail / Google Workspace par l'API Gmail : compte de service avec délégation au domaine.
//!
//! Réglages : variables d'environnement (MAIL_PROVIDER…) si elles existent, sinon l'écran
//! Administration › Emails (table `mail_settings`).

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use lettre::{
    message::{Mailbox, MultiPart},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use serde_json::{json, Value};

use crate::{
    error::AppResult,
    state::{now_ms, AppState},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Security {
    /// Port 587 en général : connexion en clair puis chiffrement (STARTTLS).
    StartTls,
    /// Port 465 en général : chiffré dès le début.
    Tls,
    /// Aucun chiffrement (relais local uniquement).
    None,
}

impl Security {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "starttls" => Some(Self::StartTls),
            "tls" => Some(Self::Tls),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GmailKey {
    pub client_email: String,
    pub private_key: String,
    pub token_uri: String,
}

impl GmailKey {
    /// Lit la clé JSON d'un compte de service Google (fichier téléchargé depuis la console Google Cloud).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(raw).map_err(|_| "Clé Google : JSON illisible".to_string())?;
        let get = |k: &str| v[k].as_str().map(str::to_string).filter(|s| !s.is_empty());
        if v["type"].as_str() != Some("service_account") {
            return Err("Clé Google : ce n'est pas la clé d'un compte de service".into());
        }
        Ok(Self {
            client_email: get("client_email").ok_or("Clé Google : client_email manquant")?,
            private_key: get("private_key").ok_or("Clé Google : private_key manquante")?,
            token_uri: get("token_uri").unwrap_or_else(|| "https://oauth2.googleapis.com/token".into()),
        })
    }
}

#[derive(Clone, Debug)]
pub enum Provider {
    Smtp { host: String, port: u16, security: Security, username: String, password: String },
    Graph { tenant: String, client_id: String, client_secret: String },
    Gmail { key: GmailKey },
}

#[derive(Clone, Debug)]
pub struct MailConfig {
    pub provider: Provider,
    pub from: String,
    pub from_name: String,
    /// Adresse du site pour les liens (PUBLIC_URL ou réglage de l'administration).
    pub site_url: Option<String>,
}

pub struct Email {
    pub to: String,
    pub subject: String,
    pub text: String,
    pub html: String,
}

/* Réglages ------------------------------------------------------------------ */

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Réglages imposés par les variables d'environnement (MAIL_PROVIDER défini), lus une fois.
pub static ENV_CONFIG: LazyLock<Option<Result<MailConfig, String>>> = LazyLock::new(|| {
    let provider = env("MAIL_PROVIDER")?;
    Some(env_config(&provider))
});

fn env_config(provider: &str) -> Result<MailConfig, String> {
    let need = |k: &str| env(k).ok_or_else(|| format!("variable {k} manquante"));
    let provider = match provider {
        "smtp" => Provider::Smtp {
            host: need("SMTP_HOST")?,
            port: env("SMTP_PORT").map(|p| p.parse().map_err(|_| "SMTP_PORT invalide".to_string())).transpose()?.unwrap_or(587),
            security: Security::parse(&env("SMTP_SECURITY").unwrap_or_else(|| "starttls".into()))
                .ok_or("SMTP_SECURITY : starttls, tls ou none")?,
            username: env("SMTP_USERNAME").unwrap_or_default(),
            password: env("SMTP_PASSWORD").unwrap_or_default(),
        },
        "graph" => Provider::Graph {
            tenant: need("GRAPH_TENANT_ID")?,
            client_id: need("GRAPH_CLIENT_ID")?,
            client_secret: need("GRAPH_CLIENT_SECRET")?,
        },
        "gmail" => {
            let raw = need("GMAIL_SERVICE_ACCOUNT")?;
            // Le contenu JSON lui-même, ou le chemin du fichier.
            let json = if raw.starts_with('{') {
                raw
            } else {
                std::fs::read_to_string(&raw).map_err(|e| format!("GMAIL_SERVICE_ACCOUNT : {e}"))?
            };
            Provider::Gmail { key: GmailKey::parse(&json)? }
        }
        _ => return Err("MAIL_PROVIDER : smtp, graph ou gmail".into()),
    };
    Ok(MailConfig {
        provider,
        from: need("MAIL_FROM")?,
        from_name: env("MAIL_FROM_NAME").unwrap_or_else(|| "Causerie".into()),
        site_url: env("PUBLIC_URL").map(|u| u.trim_end_matches('/').to_string()),
    })
}

#[derive(sqlx::FromRow)]
pub struct SettingsRow {
    pub enabled: bool,
    pub provider: String,
    pub from_address: String,
    pub from_name: String,
    pub site_url: String,
    pub smtp_host: String,
    pub smtp_port: i32,
    pub smtp_security: String,
    pub smtp_username: String,
    pub smtp_password: String,
    pub graph_tenant: String,
    pub graph_client_id: String,
    pub graph_client_secret: String,
    pub gmail_key: Option<String>,
}

pub async fn settings_row(state: &AppState) -> AppResult<Option<SettingsRow>> {
    Ok(sqlx::query_as(
        "SELECT enabled, provider, from_address, from_name, site_url, smtp_host, smtp_port, smtp_security, smtp_username, \
         smtp_password, graph_tenant, graph_client_id, graph_client_secret, gmail_key FROM mail_settings WHERE id = 1",
    )
    .fetch_optional(&state.db)
    .await?)
}

/// Transforme les réglages enregistrés en configuration d'envoi (erreur lisible si incomplets).
pub fn from_row(state: &AppState, r: &SettingsRow) -> Result<MailConfig, String> {
    let provider = match r.provider.as_str() {
        "smtp" => {
            if r.smtp_host.is_empty() {
                return Err("Serveur SMTP manquant".into());
            }
            Provider::Smtp {
                host: r.smtp_host.clone(),
                port: u16::try_from(r.smtp_port).map_err(|_| "Port SMTP invalide")?,
                security: Security::parse(&r.smtp_security).ok_or("Chiffrement SMTP inconnu")?,
                username: r.smtp_username.clone(),
                password: r.smtp_password.clone(),
            }
        }
        "graph" => {
            if r.graph_tenant.is_empty() || r.graph_client_id.is_empty() || r.graph_client_secret.is_empty() {
                return Err("Microsoft 365 : locataire, identifiant d'application et secret sont requis".into());
            }
            Provider::Graph {
                tenant: r.graph_tenant.clone(),
                client_id: r.graph_client_id.clone(),
                client_secret: r.graph_client_secret.clone(),
            }
        }
        "gmail" => Provider::Gmail {
            key: GmailKey::parse(r.gmail_key.as_deref().ok_or("Clé du compte de service Google manquante")?)?,
        },
        _ => return Err("Mode d'envoi inconnu".into()),
    };
    if r.from_address.is_empty() {
        return Err("Adresse d'expédition manquante".into());
    }
    let site = state.config.public_url.clone().or_else(|| Some(r.site_url.clone()).filter(|s| !s.is_empty()));
    Ok(MailConfig {
        provider,
        from: r.from_address.clone(),
        from_name: r.from_name.clone(),
        site_url: site.map(|s| s.trim_end_matches('/').to_string()),
    })
}

/// Configuration en vigueur ; `None` si l'envoi d'emails n'est pas activé.
pub async fn current(state: &AppState) -> AppResult<Option<MailConfig>> {
    if let Some(env) = &*ENV_CONFIG {
        return Ok(env.as_ref().ok().cloned().map(|mut c| {
            c.site_url = c.site_url.or_else(|| state.config.public_url.clone());
            c
        }));
    }
    Ok(match settings_row(state).await? {
        Some(r) if r.enabled => from_row(state, &r).ok(),
        _ => None,
    })
}

/* Mise en forme ----------------------------------------------------------------- */

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Email simple et sobre : titre, paragraphes (déjà en HTML), bouton facultatif.
pub fn layout(title: &str, paragraphs_html: &[String], button: Option<(&str, &str)>, footer: &str) -> String {
    let mut body = String::new();
    for p in paragraphs_html {
        body.push_str(&format!("<p style=\"margin:0 0 14px;line-height:1.5\">{p}</p>"));
    }
    if let Some((label, url)) = button {
        body.push_str(&format!(
            "<p style=\"margin:22px 0\"><a href=\"{}\" style=\"background:#1f7a8c;color:#fff;padding:10px 18px;border-radius:6px;text-decoration:none;font-weight:600\">{}</a></p>\
             <p style=\"margin:0 0 14px;font-size:12px;color:#66788a\">Si le bouton ne marche pas, copiez ce lien : {}</p>",
            escape(url),
            escape(label),
            escape(url)
        ));
    }
    format!(
        "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\"></head>\
         <body style=\"margin:0;background:#f5f7f9;font-family:Segoe UI,Helvetica,Arial,sans-serif;color:#1f2933\">\
         <div style=\"max-width:560px;margin:24px auto;background:#fff;border:1px solid #e3e8ec;border-radius:10px;padding:24px\">\
         <h1 style=\"font-size:19px;margin:0 0 18px\">{}</h1>{body}\
         <p style=\"margin:24px 0 0;font-size:12px;color:#95a3ae\">{}</p></div></body></html>",
        escape(title),
        escape(footer)
    )
}

/* Envoi --------------------------------------------------------------------------- */

static CLIENT: LazyLock<reqwest::Client> =
    LazyLock::new(|| reqwest::Client::builder().timeout(Duration::from_secs(20)).build().expect("client HTTP"));

/// Jetons d'accès Graph / Gmail gardés jusqu'à leur expiration : clé -> (jeton, fin en ms).
static TOKENS: LazyLock<Mutex<HashMap<String, (String, i64)>>> = LazyLock::new(Default::default);

fn cached(key: &str) -> Option<String> {
    TOKENS.lock().unwrap().get(key).filter(|(_, exp)| *exp > now_ms() + 60_000).map(|(t, _)| t.clone())
}

fn remember(key: String, token: &str, expires_in: i64) {
    TOKENS.lock().unwrap().insert(key, (token.to_string(), now_ms() + expires_in * 1000));
}

async fn read_json(resp: reqwest::Response) -> Result<(reqwest::StatusCode, Value), String> {
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
}

fn http_error(e: reqwest::Error) -> String {
    if e.is_timeout() { "délai dépassé".into() } else { e.to_string() }
}

/// Message au format standard des emails (utilisé par SMTP et par l'API Gmail).
fn mime_message(cfg: &MailConfig, mail: &Email) -> Result<Message, String> {
    let from = Mailbox::new(Some(cfg.from_name.clone()), cfg.from.parse().map_err(|_| "Adresse d'expédition invalide")?);
    let to: Mailbox = mail.to.parse().map_err(|_| format!("Adresse invalide : {}", mail.to))?;
    Message::builder()
        .from(from)
        .to(to)
        .subject(&mail.subject)
        .multipart(MultiPart::alternative_plain_html(mail.text.clone(), mail.html.clone()))
        .map_err(|e| e.to_string())
}

pub async fn send(cfg: &MailConfig, mail: &Email) -> Result<(), String> {
    match &cfg.provider {
        Provider::Smtp { host, port, security, username, password } => {
            let message = mime_message(cfg, mail)?;
            let mut builder = match security {
                Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host).map_err(|e| e.to_string())?,
                Security::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host).map_err(|e| e.to_string())?,
                Security::None => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host),
            }
            .port(*port)
            .timeout(Some(Duration::from_secs(20)));
            if !username.is_empty() {
                builder = builder.credentials(Credentials::new(username.clone(), password.clone()));
            }
            builder.build().send(message).await.map(|_| ()).map_err(|e| format!("SMTP : {e}"))
        }
        Provider::Graph { tenant, client_id, client_secret } => {
            let token = graph_token(tenant, client_id, client_secret).await?;
            let body = json!({
                "message": {
                    "subject": mail.subject,
                    "body": { "contentType": "HTML", "content": mail.html },
                    "toRecipients": [{ "emailAddress": { "address": mail.to } }],
                },
                "saveToSentItems": false,
            });
            let url = format!("https://graph.microsoft.com/v1.0/users/{}/sendMail", url_encode(&cfg.from));
            let resp = CLIENT
                .post(url)
                .bearer_auth(token)
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .map_err(http_error)?;
            let (status, v) = read_json(resp).await?;
            if status.is_success() {
                Ok(())
            } else {
                Err(format!("Microsoft 365 ({status}) : {}", v["error"]["message"].as_str().unwrap_or("refus")))
            }
        }
        Provider::Gmail { key } => {
            let token = gmail_token(key, &cfg.from).await?;
            let raw = URL_SAFE_NO_PAD.encode(mime_message(cfg, mail)?.formatted());
            let resp = CLIENT
                .post("https://gmail.googleapis.com/gmail/v1/users/me/messages/send")
                .bearer_auth(token)
                .header("content-type", "application/json")
                .body(json!({ "raw": raw }).to_string())
                .send()
                .await
                .map_err(http_error)?;
            let (status, v) = read_json(resp).await?;
            if status.is_success() {
                Ok(())
            } else {
                Err(format!("Gmail ({status}) : {}", v["error"]["message"].as_str().unwrap_or("refus")))
            }
        }
    }
}

/// Jeton d'application Microsoft (« client credentials »).
async fn graph_token(tenant: &str, client_id: &str, secret: &str) -> Result<String, String> {
    let key = format!("graph:{tenant}:{client_id}");
    if let Some(t) = cached(&key) {
        return Ok(t);
    }
    let resp = CLIENT
        .post(format!("https://login.microsoftonline.com/{}/oauth2/v2.0/token", url_encode(tenant)))
        .form(&[
            ("client_id", client_id),
            ("client_secret", secret),
            ("scope", "https://graph.microsoft.com/.default"),
            ("grant_type", "client_credentials"),
        ])
        .send()
        .await
        .map_err(http_error)?;
    let (_, v) = read_json(resp).await?;
    let token = v["access_token"].as_str().ok_or_else(|| {
        format!("Microsoft 365 : jeton refusé ({})", v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("?"))
    })?;
    remember(key, token, v["expires_in"].as_i64().unwrap_or(3000));
    Ok(token.to_string())
}

/// Jeton Google : le compte de service signe une demande au nom de l'adresse d'expédition.
async fn gmail_token(key: &GmailKey, from: &str) -> Result<String, String> {
    let cache_key = format!("gmail:{}:{from}", key.client_email);
    if let Some(t) = cached(&cache_key) {
        return Ok(t);
    }
    let iat = now_ms() / 1000;
    let claims = json!({
        "iss": key.client_email,
        "sub": from,
        "scope": "https://www.googleapis.com/auth/gmail.send",
        "aud": key.token_uri,
        "iat": iat,
        "exp": iat + 3600,
    });
    let signing = jsonwebtoken::EncodingKey::from_rsa_pem(key.private_key.as_bytes())
        .map_err(|_| "Clé Google : clé privée illisible".to_string())?;
    let assertion = jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256), &claims, &signing)
        .map_err(|e| format!("Clé Google : {e}"))?;
    let resp = CLIENT
        .post(&key.token_uri)
        .form(&[("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", assertion.as_str())])
        .send()
        .await
        .map_err(http_error)?;
    let (_, v) = read_json(resp).await?;
    let token = v["access_token"].as_str().ok_or_else(|| {
        format!("Google : jeton refusé ({})", v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("?"))
    })?;
    remember(cache_key, token, v["expires_in"].as_i64().unwrap_or(3000));
    Ok(token.to_string())
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Envoi en tâche de fond (les requêtes n'attendent pas le serveur de messagerie) ; échecs journalisés.
pub fn send_later(cfg: MailConfig, mail: Email) {
    tokio::spawn(async move {
        if let Err(e) = send(&cfg, &mail).await {
            tracing::warn!("email à {} non envoyé : {e}", mail.to);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cle_google() {
        assert!(GmailKey::parse("{}").is_err());
        let k = GmailKey::parse(r#"{"type":"service_account","client_email":"a@b.iam.gserviceaccount.com","private_key":"-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----\n"}"#).unwrap();
        assert_eq!(k.token_uri, "https://oauth2.googleapis.com/token");
    }

    #[test]
    fn mise_en_forme() {
        let html = layout("Titre <x>", &["a".into()], Some(("Ouvrir", "https://e.fr/?a=1&b=2")), "pied");
        assert!(html.contains("Titre &lt;x&gt;") && html.contains("?a=1&amp;b=2"));
        assert_eq!(url_encode("a b@c.fr"), "a%20b@c.fr");
    }
}
