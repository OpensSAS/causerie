-- Suivi des fils, notifications par salon, messages directs à plusieurs, photos de profil et statuts.

-- Fils suivis : l'auteur du message d'origine, ceux qui répondent et ceux qui y sont mentionnés.
CREATE TABLE thread_follows (
  message_id   BIGINT NOT NULL,              -- message d'origine du fil
  user_id      BIGINT NOT NULL,
  last_read_id BIGINT NOT NULL DEFAULT 0,    -- dernière réponse lue
  following    BOOLEAN NOT NULL DEFAULT TRUE, -- FALSE : ne plus suivre (même si on y est mentionné)
  created_at   BIGINT NOT NULL,
  PRIMARY KEY (message_id, user_id),
  KEY thread_follows_user (user_id),
  CONSTRAINT thread_follows_message_fk FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE,
  CONSTRAINT thread_follows_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Réglage des notifications par salon : default (messages directs : tout ; canaux : mentions) | all | mentions | none.
ALTER TABLE room_members ADD COLUMN notify VARCHAR(8) NOT NULL DEFAULT 'default';

-- Messages directs à plusieurs : la clé liste tous les participants.
ALTER TABLE rooms MODIFY dm_key VARCHAR(255) CHARACTER SET ascii NULL;

-- Photo de profil (nom du fichier dans DATA_DIR/avatars) et statut.
ALTER TABLE users
  ADD COLUMN avatar      CHAR(32) CHARACTER SET ascii NULL,
  ADD COLUMN status      VARCHAR(8) NOT NULL DEFAULT 'auto',   -- auto | away | busy
  ADD COLUMN status_text VARCHAR(100) NOT NULL DEFAULT '';
