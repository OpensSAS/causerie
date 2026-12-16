-- Synchronisation SSO sans que la personne se reconnecte (plan B générique) : jeton de
-- renouvellement reçu du fournisseur à la connexion, quand il en donne un.
CREATE TABLE sso_tokens (
  user_id BIGINT NOT NULL PRIMARY KEY,
  refresh_token TEXT NOT NULL,
  updated_at BIGINT NOT NULL,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);
