-- Connexion unique (SSO / OpenID Connect).
-- Adresse email des comptes : sert à relier un compte existant à l'identité SSO de la même personne.
ALTER TABLE users ADD COLUMN email VARCHAR(255) NULL, ADD UNIQUE KEY users_email (email);

-- Identité chez le fournisseur (issuer + subject) -> compte Causerie.
CREATE TABLE user_identities (
  issuer VARCHAR(255) NOT NULL,
  subject VARCHAR(255) NOT NULL,
  user_id BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (issuer, subject),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

-- Connexions SSO en cours (quelques minutes au plus).
CREATE TABLE oidc_logins (
  state CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL PRIMARY KEY,
  verifier CHAR(43) NOT NULL, -- PKCE
  nonce CHAR(43) NOT NULL,
  client VARCHAR(8) NOT NULL, -- web | app
  return_to VARCHAR(255) NOT NULL,
  created_at BIGINT NOT NULL
);

-- Code à usage unique remis à la page après la connexion, échangé contre une session.
CREATE TABLE oidc_codes (
  code CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL PRIMARY KEY,
  user_id BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);
