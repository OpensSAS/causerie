-- Accès d'assistants IA (MCP) au nom d'un utilisateur, autorisé par OAuth 2.1.
-- Applications clientes (enregistrement dynamique, RFC 7591).
CREATE TABLE oauth_clients (
  client_id CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL PRIMARY KEY,
  client_name VARCHAR(200) NOT NULL,
  redirect_uris TEXT NOT NULL, -- JSON
  created_at BIGINT NOT NULL
);

-- Codes d'autorisation (quelques minutes), stockés sous forme d'empreinte.
CREATE TABLE oauth_codes (
  code_hash CHAR(64) NOT NULL PRIMARY KEY,
  client_id CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
  user_id BIGINT NOT NULL,
  redirect_uri VARCHAR(500) NOT NULL,
  code_challenge VARCHAR(128) NOT NULL,
  scope VARCHAR(64) NOT NULL,
  resource VARCHAR(500) NOT NULL DEFAULT '',
  created_at BIGINT NOT NULL,
  FOREIGN KEY (client_id) REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

-- Jetons d'accès (1 h) et de renouvellement (30 jours, à usage unique), sous forme d'empreinte.
CREATE TABLE oauth_tokens (
  token_hash CHAR(64) NOT NULL PRIMARY KEY,
  kind VARCHAR(8) NOT NULL, -- access | refresh
  client_id CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
  user_id BIGINT NOT NULL,
  scope VARCHAR(64) NOT NULL,
  resource VARCHAR(500) NOT NULL DEFAULT '',
  expires_at BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  INDEX (user_id, client_id),
  FOREIGN KEY (client_id) REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);
