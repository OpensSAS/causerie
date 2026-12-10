-- Envoi d'emails : réglages modifiables depuis l'administration (une seule ligne, id = 1).
-- Les variables d'environnement MAIL_*, si MAIL_PROVIDER est défini, restent prioritaires.
CREATE TABLE mail_settings (
  id TINYINT NOT NULL PRIMARY KEY,
  enabled BOOLEAN NOT NULL DEFAULT FALSE,
  provider VARCHAR(8) NOT NULL DEFAULT 'smtp',          -- smtp | graph | gmail
  from_address VARCHAR(255) NOT NULL DEFAULT '',
  from_name VARCHAR(80) NOT NULL DEFAULT 'Causerie',
  site_url VARCHAR(255) NOT NULL DEFAULT '',             -- adresse du site, pour les liens des emails
  smtp_host VARCHAR(255) NOT NULL DEFAULT '',
  smtp_port INT NOT NULL DEFAULT 587,
  smtp_security VARCHAR(8) NOT NULL DEFAULT 'starttls',  -- starttls | tls | none
  smtp_username VARCHAR(255) NOT NULL DEFAULT '',
  smtp_password VARCHAR(512) NOT NULL DEFAULT '',
  graph_tenant VARCHAR(255) NOT NULL DEFAULT '',
  graph_client_id VARCHAR(255) NOT NULL DEFAULT '',
  graph_client_secret VARCHAR(512) NOT NULL DEFAULT '',
  gmail_key TEXT NULL,                                   -- clé JSON du compte de service Google
  updated_at BIGINT NOT NULL DEFAULT 0
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Liens envoyés par email (vérification d'adresse, mot de passe oublié). Seule l'empreinte est gardée.
CREATE TABLE email_tokens (
  token_hash CHAR(64) CHARACTER SET ascii NOT NULL PRIMARY KEY,
  user_id BIGINT NOT NULL,
  kind VARCHAR(8) NOT NULL,                              -- verify | reset
  email VARCHAR(255) NOT NULL,
  expires_at BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  KEY email_tokens_user (user_id, kind),
  CONSTRAINT email_tokens_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Emails de messages manqués : délai choisi par chacun (0 : jamais), dernier message traité, dernier envoi.
ALTER TABLE users
  ADD COLUMN email_notify_minutes INT NOT NULL DEFAULT 15,
  ADD COLUMN email_notified_id BIGINT NOT NULL DEFAULT 0,
  ADD COLUMN email_last_at BIGINT NOT NULL DEFAULT 0;
-- Pas d'email pour l'historique déjà présent.
UPDATE users SET email_notified_id = (SELECT COALESCE(MAX(id), 0) FROM messages);

-- Invitation envoyée à une adresse précise : l'adresse est vérifiée par le fait même d'ouvrir le lien.
ALTER TABLE invites ADD COLUMN email VARCHAR(255) NULL;
