-- Webhooks, gérés par les administrateurs.
--  in  : un outil publie dans un canal en appelant /api/hooks/<jeton>.
--  out : Causerie envoie chaque nouveau message du canal à une adresse ; la réponse
--        {"text": "..."} éventuelle est publiée dans le canal.
CREATE TABLE webhooks (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  kind VARCHAR(8) NOT NULL,
  room_id BIGINT NOT NULL,
  name VARCHAR(80) NOT NULL,
  token VARCHAR(64) NOT NULL, -- entrant : jeton de l'adresse ; sortant : secret de signature
  url VARCHAR(500) NOT NULL DEFAULT '',
  trigger_words VARCHAR(255) NOT NULL DEFAULT '', -- sortant : mots déclencheurs (vide = tous les messages)
  enabled BOOLEAN NOT NULL DEFAULT TRUE,
  created_by BIGINT NULL,
  created_at BIGINT NOT NULL,
  last_at BIGINT NULL,
  last_status VARCHAR(255) NOT NULL DEFAULT '',
  UNIQUE KEY webhooks_token (token),
  FOREIGN KEY (room_id) REFERENCES rooms(id) ON DELETE CASCADE,
  FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL
);

-- Messages publiés par un webhook : pas d'utilisateur, un nom affiché.
ALTER TABLE messages ADD COLUMN webhook_id BIGINT NULL, ADD COLUMN bot_name VARCHAR(80) NULL,
  ADD FOREIGN KEY (webhook_id) REFERENCES webhooks(id) ON DELETE SET NULL;
