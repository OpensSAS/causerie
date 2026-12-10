-- Bots : comptes techniques (sans mot de passe) qui utilisent l'API avec un jeton.
ALTER TABLE users ADD COLUMN bot BOOLEAN NOT NULL DEFAULT FALSE;

-- Jetons d'API des bots, stockés sous forme d'empreinte SHA-256 ; ils n'expirent pas.
CREATE TABLE bot_tokens (
  token_hash CHAR(64) CHARACTER SET ascii NOT NULL PRIMARY KEY,
  user_id BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  last_used BIGINT NULL,
  KEY bot_tokens_user (user_id),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Commandes « / » : « /meteo Paris » appelle un service externe qui répond.
CREATE TABLE slash_commands (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  name VARCHAR(32) NOT NULL,          -- sans la barre oblique, en minuscules
  description VARCHAR(200) NOT NULL DEFAULT '',
  usage_hint VARCHAR(100) NOT NULL DEFAULT '',  -- ex. « <ville> »
  url VARCHAR(500) NOT NULL,
  secret VARCHAR(64) NOT NULL,        -- signature HMAC des appels
  display_name VARCHAR(80) NOT NULL,  -- nom affiché sur les réponses publiques
  enabled BOOLEAN NOT NULL DEFAULT TRUE,
  created_by BIGINT NULL,
  created_at BIGINT NOT NULL,
  last_at BIGINT NULL,
  last_status VARCHAR(255) NOT NULL DEFAULT '',
  UNIQUE KEY slash_commands_name (name),
  FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
