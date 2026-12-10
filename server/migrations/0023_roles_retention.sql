-- Rôles : « admin » a tous les droits ; « user », « guest » et les rôles personnalisés
-- ont une liste de permissions modifiable (grille dans les réglages).
ALTER TABLE users MODIFY role VARCHAR(40) NOT NULL DEFAULT 'user';

CREATE TABLE roles (
  name VARCHAR(40) NOT NULL PRIMARY KEY,
  label VARCHAR(60) NOT NULL,
  description VARCHAR(200) NOT NULL DEFAULT '',
  permissions TEXT NOT NULL,
  builtin BOOLEAN NOT NULL DEFAULT FALSE,
  created_at BIGINT NOT NULL
) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;

INSERT INTO roles (name, label, description, permissions, builtin, created_at) VALUES
 ('user', 'Utilisateur', 'Rôle par défaut des comptes',
  '["create-channel","create-private","create-team","create-discussion","start-dm","browse-directory","upload-files","edit-own-messages","delete-own-messages","mention-all","create-polls","react"]',
  TRUE, 0),
 ('guest', 'Invité', 'Comptes externes, limités aux canaux où on les ajoute',
  '["start-dm","upload-files","edit-own-messages","delete-own-messages","react"]',
  TRUE, 0);

-- Rétention : durée de conservation par canal (jours ; NULL : règle générale ; 0 : sans limite).
ALTER TABLE rooms ADD COLUMN retention_days INT NULL;
