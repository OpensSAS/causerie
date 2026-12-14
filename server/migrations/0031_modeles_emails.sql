-- Modèles d'emails modifiés par l'administrateur : objet, page HTML complète et version texte.
-- Sans ligne pour un email, le modèle d'origine (dans le code) s'applique.
CREATE TABLE mail_templates (
  kind       VARCHAR(20) NOT NULL PRIMARY KEY,
  subject    VARCHAR(200) NOT NULL,
  html       MEDIUMTEXT NOT NULL,
  body_text  TEXT NOT NULL,
  updated_at BIGINT NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
