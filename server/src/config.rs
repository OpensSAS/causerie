use std::{env, path::PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub data_dir: PathBuf,
    /// `open` : tout le monde peut créer un compte ; `closed` : seuls les admins.
    /// Le tout premier compte est toujours administrateur.
    pub open_registration: bool,
    pub max_upload_bytes: u64,
    /// Cookie `Secure` (à activer derrière HTTPS).
    pub secure_cookies: bool,
    pub web_dir: PathBuf,
    pub session_days: i64,
    /// Origines autorisées en plus du site lui-même (applications Tauri, etc.).
    pub allowed_origins: Vec<String>,
    /// Aperçus de liens : le serveur lit les pages partagées (LINK_PREVIEWS=false pour couper).
    pub link_previews: bool,
    /// Adresse publique du site (ex. https://chat.exemple.fr), pour les liens envoyés aux outils.
    /// Facultative : sans elle, l'adresse est déduite de la requête quand c'est possible.
    pub public_url: Option<String>,
    /// Connexion unique OpenID Connect (Microsoft 365, Google, Keycloak, Authentik…).
    pub oidc: Option<OidcConfig>,
}

#[derive(Clone, Debug)]
pub struct OidcConfig {
    /// Adresse du fournisseur, ex. https://login.microsoftonline.com/<tenant>/v2.0
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// Texte du bouton : « Se connecter avec <name> ».
    pub name: String,
    pub scopes: String,
    /// Domaines email autorisés (vide : tous). Ex. opens.fr,exemple.org
    pub allowed_domains: Vec<String>,
    /// Créer le compte à la première connexion (sinon, seuls les comptes existants, reliés par l'email).
    pub auto_create: bool,
    /// Considérer l'email comme vérifié même sans la mention email_verified
    /// (Microsoft Entra ne l'envoie pas). À n'activer que pour un fournisseur de confiance.
    pub trust_email: bool,
}

/// « opens.fr, @exemple.org » -> ["opens.fr", "exemple.org"]
pub fn parse_domains(raw: &str) -> Vec<String> {
    raw.split([',', ' ', '\n', ';'])
        .map(|d| d.trim().trim_start_matches('@').to_lowercase())
        .filter(|d| !d.is_empty())
        .collect()
}

fn var(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_string())
}

impl Config {
    pub fn from_env() -> Self {
        let mut allowed: Vec<String> = [
            // Origines des applications Tauri selon la plateforme.
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        allowed.extend(
            var("ALLOWED_ORIGINS", "")
                .split(',')
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty()),
        );

        Config {
            database_url: env::var("DATABASE_URL")
                .expect("DATABASE_URL manquant (ex. mysql://causerie:motdepasse@localhost:3306/causerie)"),
            port: var("PORT", "3000").parse().expect("PORT invalide"),
            data_dir: PathBuf::from(var("DATA_DIR", "./data")),
            open_registration: var("REGISTRATION", "closed") == "open",
            max_upload_bytes: var("MAX_UPLOAD_MB", "50").parse::<u64>().expect("MAX_UPLOAD_MB invalide") * 1024 * 1024,
            // Sans réglage explicite : cookie « Secure » dès que l'adresse publique est en https.
            secure_cookies: match env::var("SECURE_COOKIES").ok().as_deref() {
                Some("true") => true,
                Some("false") => false,
                _ => env::var("PUBLIC_URL").is_ok_and(|u| u.trim().starts_with("https://")),
            },
            web_dir: PathBuf::from(var("WEB_DIR", "../app/dist")),
            session_days: var("SESSION_DAYS", "30").parse().expect("SESSION_DAYS invalide"),
            allowed_origins: allowed,
            link_previews: var("LINK_PREVIEWS", "true") != "false",
            oidc: match (env::var("OIDC_ISSUER"), env::var("OIDC_CLIENT_ID")) {
                (Ok(issuer), Ok(client_id)) if !issuer.trim().is_empty() && !client_id.trim().is_empty() => Some(OidcConfig {
                    issuer: issuer.trim().trim_end_matches('/').to_string(),
                    client_id: client_id.trim().to_string(),
                    client_secret: var("OIDC_CLIENT_SECRET", ""),
                    name: var("OIDC_NAME", "SSO"),
                    scopes: var("OIDC_SCOPES", "openid email profile"),
                    allowed_domains: parse_domains(&var("OIDC_ALLOWED_DOMAINS", "")),
                    auto_create: var("OIDC_AUTO_CREATE", "true") != "false",
                    trust_email: var("OIDC_TRUST_EMAIL", "false") == "true",
                }),
                _ => None,
            },
            public_url: env::var("PUBLIC_URL").ok().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty()),
        }
    }
}
