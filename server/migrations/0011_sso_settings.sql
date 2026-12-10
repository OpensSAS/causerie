-- Réglages SSO modifiables depuis l'administration (une seule ligne, id = 1).
-- Les variables d'environnement OIDC_*, si elles sont définies, restent prioritaires.
CREATE TABLE sso_settings (
  id TINYINT NOT NULL PRIMARY KEY,
  enabled BOOLEAN NOT NULL DEFAULT FALSE,
  issuer VARCHAR(255) NOT NULL DEFAULT '',
  client_id VARCHAR(255) NOT NULL DEFAULT '',
  client_secret VARCHAR(512) NOT NULL DEFAULT '',
  name VARCHAR(64) NOT NULL DEFAULT 'SSO',
  scopes VARCHAR(255) NOT NULL DEFAULT 'openid email profile',
  allowed_domains VARCHAR(1024) NOT NULL DEFAULT '',
  auto_create BOOLEAN NOT NULL DEFAULT TRUE,
  trust_email BOOLEAN NOT NULL DEFAULT FALSE,
  updated_at BIGINT NOT NULL DEFAULT 0
);
