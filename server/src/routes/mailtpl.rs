//! Modèles des emails : objet, page HTML complète et version texte, modifiables par l'administrateur.
//!
//! Chaque email a un modèle d'origine (ci-dessous) ; l'administrateur peut le remplacer (table
//! `mail_templates`) et y revenir. Les variables s'écrivent `{{nom}}` : dans le HTML leur valeur est
//! échappée, sauf celles qui sont elles-mêmes du HTML préparé par Causerie (liste des messages, mot de
//! l'invitant).

use std::sync::LazyLock;

use axum::{
    body::Bytes,
    extract::{Path, State},
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{account::clean_email, ok, parse};
use crate::{
    auth::AdminUser,
    error::{AppError, AppResult},
    fail,
    mail::{self, Email, ENV_CONFIG},
    state::{now_ms, AppState},
};

/// Un email que Causerie envoie : (clé, nom, quand il part, variables avec leur explication).
type Kind = (&'static str, &'static str, &'static str, &'static [(&'static str, &'static str)]);

const SITE: (&str, &str) = ("site", "Nom du site (réglage « Personnalisation »)");

pub const KINDS: &[Kind] = &[
    (
        "verify",
        "Confirmation d'adresse",
        "Envoyé quand quelqu'un ajoute ou change son adresse email.",
        &[("nom", "Nom affiché du destinataire"), ("lien", "Lien de confirmation, valable 2 jours (obligatoire)"), SITE],
    ),
    (
        "reset",
        "Mot de passe oublié",
        "Envoyé à la demande d'un nouveau mot de passe.",
        &[("nom", "Nom affiché du destinataire"), ("lien", "Lien pour choisir un nouveau mot de passe, valable une heure (obligatoire)"), SITE],
    ),
    (
        "invite",
        "Invitation",
        "Envoyé aux adresses invitées depuis Administration › Invitations.",
        &[
            ("invitant", "Nom de la personne qui invite"),
            ("note", "Mot de l'invitant : un paragraphe entier, vide s'il n'a rien écrit"),
            ("lien", "Lien personnel pour créer le compte (obligatoire)"),
            SITE,
        ],
    ),
    (
        "digest",
        "Résumé des messages manqués",
        "Envoyé aux personnes absentes, à la fréquence qu'elles ont choisie.",
        &[
            ("nom", "Nom affiché du destinataire"),
            ("nombre", "« 1 message non lu » ou « 3 messages non lus »"),
            ("messages", "La liste des messages manqués, mise en forme par Causerie"),
            ("lien", "Adresse du site"),
            SITE,
        ],
    ),
];

const P: &str = "margin:0 0 14px;line-height:1.5";

/// Modèle d'origine : (objet, HTML, texte).
fn default_of(kind: &str) -> (String, String, String) {
    let footer = "Email envoyé automatiquement par {{site}}.";
    let p = |s: &str| s.to_string();
    let (subject, html, text): (String, String, String) = match kind {
        "verify" => (
            "Confirmez votre adresse email".into(),
            mail::layout(
                "Confirmez votre adresse email",
                &[p("Bonjour {{nom}},"), p("Cliquez sur le bouton pour confirmer que cette adresse est bien la vôtre. Le lien est valable 2 jours.")],
                Some(("Confirmer mon adresse", "{{lien}}")),
                footer,
            ),
            "Bonjour {{nom}},\n\nPour confirmer votre adresse email sur {{site}}, ouvrez ce lien (valable 2 jours) :\n{{lien}}\n".into(),
        ),
        "reset" => (
            "{{site}} : nouveau mot de passe".into(),
            mail::layout(
                "Nouveau mot de passe",
                &[
                    p("Bonjour {{nom}},"),
                    p("Quelqu'un (vous, sans doute) a demandé à changer le mot de passe de votre compte {{site}}. Le lien est valable une heure."),
                    p("Si vous n'avez rien demandé, ignorez cet email : votre mot de passe reste le même."),
                ],
                Some(("Choisir un nouveau mot de passe", "{{lien}}")),
                footer,
            ),
            "Bonjour {{nom}},\n\nPour choisir un nouveau mot de passe {{site}}, ouvrez ce lien (valable une heure) :\n{{lien}}\n\n\
             Si vous n'avez rien demandé, ignorez cet email."
                .into(),
        ),
        "invite" => (
            "{{invitant}} vous invite sur {{site}}".into(),
            mail::layout(
                "Invitation à {{site}}",
                &[
                    p("{{invitant}} vous invite à rejoindre {{site}}, la messagerie de l'équipe."),
                    p("Cliquez sur le bouton pour choisir votre identifiant et votre mot de passe. Le lien vous est personnel."),
                ],
                Some(("Créer mon compte", "{{lien}}")),
                footer,
            )
            // Le mot de l'invitant est un paragraphe à part, absent s'il n'a rien écrit.
            .replacen("<p style=\"margin:22px 0\">", "{{note}}<p style=\"margin:22px 0\">", 1),
            "{{invitant}} vous invite à rejoindre {{site}}.\n\n{{note}}Créez votre compte avec ce lien personnel :\n{{lien}}\n".into(),
        ),
        _ => (
            "{{nombre}} sur {{site}}".into(),
            mail::layout(
                "{{nombre}} sur {{site}}",
                &[p("Bonjour {{nom}},"), p("Pendant votre absence :")],
                Some(("Ouvrir {{site}}", "{{lien}}")),
                "Pour changer la fréquence de ces emails ou les couper : {{site}} › Mon profil › Emails.",
            )
            .replacen("<p style=\"margin:22px 0\">", "{{messages}}<p style=\"margin:22px 0\">", 1),
            "Bonjour {{nom}},\n\nVous avez des messages non lus sur {{site}} :\n\n{{messages}}\
             Pour changer la fréquence de ces emails ou les couper : {{site}} › Mon profil › Emails."
                .into(),
        ),
    };
    // Une balise par ligne : le modèle se lit et se modifie dans l'éditeur des réglages.
    (subject, html.replace("><", ">\n<").replace("}}<", "}}\n<"), text)
}

/// Une valeur à placer dans le modèle. `html` : forme HTML déjà prête (sinon le texte, échappé).
pub struct Var {
    name: &'static str,
    text: String,
    html: Option<String>,
}

pub fn var(name: &'static str, text: impl Into<String>) -> Var {
    Var { name, text: text.into(), html: None }
}

pub fn var_html(name: &'static str, text: impl Into<String>, html: impl Into<String>) -> Var {
    Var { name, text: text.into(), html: Some(html.into()) }
}

/// Paragraphe au style des modèles d'origine (pour les variables qui sont du HTML).
pub fn paragraph(inner_html: &str) -> String {
    format!("<p style=\"{P}\">{inner_html}</p>")
}

static VAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*([a-z_]+)\s*\}\}").unwrap());

fn fill(template: &str, vars: &[Var], html: bool) -> String {
    VAR_RE
        .replace_all(template, |cap: &regex::Captures| match vars.iter().find(|v| v.name == &cap[1]) {
            Some(v) if html => v.html.clone().unwrap_or_else(|| mail::escape(&v.text)),
            Some(v) => v.text.clone(),
            // Variable inconnue : laissée telle quelle, l'erreur se voit à l'aperçu.
            None => cap[0].to_string(),
        })
        .into_owned()
}

/// Modèle prêt à remplir (celui de l'administrateur, sinon celui d'origine).
pub struct Template {
    subject: String,
    html: String,
    text: String,
    site: String,
}

impl Template {
    pub fn email(&self, to: String, mut vars: Vec<Var>) -> Email {
        vars.push(var("site", self.site.clone()));
        Email {
            to,
            // Un objet tient sur une ligne.
            subject: fill(&self.subject, &vars, false).replace(['\r', '\n'], " "),
            html: fill(&self.html, &vars, true),
            text: fill(&self.text, &vars, false),
        }
    }
}

async fn stored(state: &AppState, kind: &str) -> AppResult<Option<(String, String, String)>> {
    Ok(sqlx::query_as("SELECT subject, html, body_text FROM mail_templates WHERE kind = ?").bind(kind).fetch_optional(&state.db).await?)
}

pub async fn load(state: &AppState, kind: &str) -> AppResult<Template> {
    let (subject, html, text) = match stored(state, kind).await? {
        Some(t) => t,
        None => default_of(kind),
    };
    Ok(Template { subject, html, text, site: super::branding::site_name(state).await })
}

/* Administration -------------------------------------------------------------------- */

fn kind_of(key: &str) -> AppResult<&'static Kind> {
    KINDS.iter().find(|k| k.0 == key).ok_or_else(|| AppError::not_found("Modèle inconnu"))
}

/// Valeurs d'exemple pour l'aperçu et l'email d'essai.
fn samples(kind: &str) -> Vec<Var> {
    let link = "https://exemple.fr/lien-d-exemple";
    match kind {
        "verify" | "reset" => vec![var("nom", "Camille Martin"), var("lien", link)],
        "invite" => vec![
            var("invitant", "Camille Martin"),
            var_html("note", "« Bienvenue dans l'équipe ! »\n\n", paragraph("« Bienvenue dans l'équipe ! »")),
            var("lien", link),
        ],
        _ => vec![
            var("nom", "Camille Martin"),
            var("nombre", "2 messages non lus"),
            var_html(
                "messages",
                "Alex Durand — #general\nLa réunion est avancée à 10 h.\n\nSacha Petit — message direct · vous êtes mentionné\nTu peux relire le devis ?\n\n",
                format!(
                    "{}{}",
                    paragraph("<span style=\"color:#66788a;font-size:13px\">Alex Durand — #general</span><br>La réunion est avancée à 10 h."),
                    paragraph("<span style=\"color:#66788a;font-size:13px\">Sacha Petit — message direct · vous êtes mentionné</span><br>Tu peux relire le devis ?")
                ),
            ),
            var("lien", "https://exemple.fr"),
        ],
    }
}

/// GET /api/admin/mail/templates
pub async fn list(State(state): State<AppState>, _admin: AdminUser) -> AppResult<Json<Value>> {
    let mut out = Vec::new();
    for (key, label, description, vars) in KINDS {
        let custom = stored(&state, key).await?;
        let (subject, html, text) = custom.clone().unwrap_or_else(|| default_of(key));
        out.push(json!({
            "kind": key, "label": label, "description": description,
            "variables": vars.iter().map(|(n, d)| json!({ "name": n, "description": d })).collect::<Vec<_>>(),
            "subject": subject, "html": html, "text": text, "custom": custom.is_some(),
        }));
    }
    Ok(Json(json!({ "templates": out })))
}

#[derive(Deserialize)]
pub struct Draft {
    subject: String,
    html: String,
    text: String,
    /// Destinataire de l'email d'essai.
    #[serde(default)]
    to: String,
}

fn check(kind: &Kind, d: &Draft) -> AppResult<()> {
    if d.subject.trim().is_empty() || d.subject.chars().count() > 200 {
        fail!(bad_request, "Objet manquant ou trop long (200 caractères au plus)");
    }
    if d.html.trim().is_empty() || d.html.len() > 300_000 {
        fail!(bad_request, "HTML manquant ou trop lourd (300 Ko au plus)");
    }
    if d.text.trim().is_empty() || d.text.len() > 30_000 {
        fail!(bad_request, "Version texte manquante ou trop longue");
    }
    // Sans le lien, l'email ne sert à rien : on refuse d'enregistrer.
    if kind.0 != "digest" {
        let has = |s: &str| VAR_RE.captures_iter(s).any(|c| &c[1] == "lien");
        if !has(&d.html) || !has(&d.text) {
            fail!(bad_request, "Le HTML et la version texte doivent tous deux contenir {{{{lien}}}}");
        }
    }
    Ok(())
}

/// PUT /api/admin/mail/templates/{kind}
pub async fn save(State(state): State<AppState>, _admin: AdminUser, Path(key): Path<String>, body: Bytes) -> AppResult<Json<Value>> {
    let kind = kind_of(&key)?;
    let d: Draft = parse(&body)?;
    check(kind, &d)?;
    sqlx::query(
        "INSERT INTO mail_templates (kind, subject, html, body_text, updated_at) VALUES (?, ?, ?, ?, ?)
         ON DUPLICATE KEY UPDATE subject = VALUES(subject), html = VALUES(html), body_text = VALUES(body_text), updated_at = VALUES(updated_at)",
    )
    .bind(kind.0)
    .bind(d.subject.trim())
    .bind(&d.html)
    .bind(&d.text)
    .bind(now_ms())
    .execute(&state.db)
    .await?;
    Ok(ok())
}

/// DELETE /api/admin/mail/templates/{kind} : retour au modèle d'origine.
pub async fn reset(State(state): State<AppState>, _admin: AdminUser, Path(key): Path<String>) -> AppResult<Json<Value>> {
    let kind = kind_of(&key)?;
    sqlx::query("DELETE FROM mail_templates WHERE kind = ?").bind(kind.0).execute(&state.db).await?;
    let (subject, html, text) = default_of(kind.0);
    Ok(Json(json!({ "subject": subject, "html": html, "text": text })))
}

async fn draft_email(state: &AppState, kind: &Kind, d: Draft, to: String) -> Email {
    let t = Template { subject: d.subject, html: d.html, text: d.text, site: super::branding::site_name(state).await };
    t.email(to, samples(kind.0))
}

/// POST /api/admin/mail/templates/{kind}/preview : le brouillon rempli avec des valeurs d'exemple.
pub async fn preview(State(state): State<AppState>, _admin: AdminUser, Path(key): Path<String>, body: Bytes) -> AppResult<Json<Value>> {
    let kind = kind_of(&key)?;
    let d: Draft = parse(&body)?;
    let m = draft_email(&state, kind, d, String::new()).await;
    Ok(Json(json!({ "subject": m.subject, "html": m.html, "text": m.text })))
}

/// POST /api/admin/mail/templates/{kind}/test : envoie le brouillon, rempli avec des valeurs d'exemple.
pub async fn test(State(state): State<AppState>, _admin: AdminUser, Path(key): Path<String>, body: Bytes) -> AppResult<Json<Value>> {
    let kind = kind_of(&key)?;
    let d: Draft = parse(&body)?;
    check(kind, &d)?;
    let to = clean_email(&d.to)?.ok_or_else(|| AppError::bad_request("Adresse du destinataire manquante"))?;
    let cfg = match &*ENV_CONFIG {
        Some(Ok(c)) => c.clone(),
        Some(Err(e)) => fail!(bad_request, "{}", e),
        None => {
            let r = mail::settings_row(&state).await?.ok_or_else(|| AppError::bad_request("Réglez d'abord l'envoi des emails"))?;
            mail::from_row(&state, &r).map_err(AppError::bad_request)?
        }
    };
    let m = draft_email(&state, kind, d, to).await;
    Ok(Json(match mail::send(&cfg, &m).await {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remplissage() {
        let vars = vec![var("nom", "A <b>"), var_html("note", "mot\n", "<p>mot</p>")];
        assert_eq!(fill("Bonjour {{nom}} {{ note }}{{inconnu}}", &vars, true), "Bonjour A &lt;b&gt; <p>mot</p>{{inconnu}}");
        assert_eq!(fill("Bonjour {{nom}} {{note}}", &vars, false), "Bonjour A <b> mot\n");
    }

    #[test]
    fn modeles_d_origine() {
        for (key, ..) in KINDS {
            let (subject, html, text) = default_of(key);
            assert!(!subject.is_empty() && html.contains("{{lien}}") && text.contains("{{site}}"), "{key}");
        }
        assert!(default_of("invite").1.contains("{{note}}\n<p") && default_of("digest").1.contains("{{messages}}\n<p"));
    }
}
