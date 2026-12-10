-- Citations, épingles, messages mis de côté, canaux en lecture seule ou archivés, aperçus de liens.

ALTER TABLE messages
  ADD COLUMN quoted_id BIGINT NULL,                 -- message cité (même salon)
  ADD COLUMN pinned_at BIGINT NULL,
  ADD COLUMN pinned_by BIGINT NULL,
  ADD KEY messages_pinned (room_id, pinned_at),
  ADD CONSTRAINT messages_quoted_fk FOREIGN KEY (quoted_id) REFERENCES messages(id) ON DELETE SET NULL,
  ADD CONSTRAINT messages_pinned_by_fk FOREIGN KEY (pinned_by) REFERENCES users(id) ON DELETE SET NULL;

-- Messages mis de côté par chacun (favoris personnels).
CREATE TABLE saved_messages (
  user_id    BIGINT NOT NULL,
  message_id BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (user_id, message_id),
  KEY saved_messages_recent (user_id, created_at),
  CONSTRAINT saved_messages_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
  CONSTRAINT saved_messages_message_fk FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Canal « annonces » : seuls le propriétaire et les modérateurs écrivent (les autres répondent en fil).
-- Canal archivé : conservé et consultable, mais plus personne n'y écrit.
ALTER TABLE rooms
  ADD COLUMN read_only BOOLEAN NOT NULL DEFAULT FALSE,
  ADD COLUMN archived  BOOLEAN NOT NULL DEFAULT FALSE;

-- Aperçus de liens, gardés en cache (la page n'est lue qu'une fois par jour au plus).
CREATE TABLE link_previews (
  url_hash    CHAR(64) CHARACTER SET ascii NOT NULL PRIMARY KEY,  -- SHA-256 de l'adresse
  url         VARCHAR(2048) NOT NULL,
  ok          BOOLEAN NOT NULL,
  title       VARCHAR(300) NOT NULL DEFAULT '',
  description VARCHAR(500) NOT NULL DEFAULT '',
  image       VARCHAR(2048) NOT NULL DEFAULT '',
  site        VARCHAR(100) NOT NULL DEFAULT '',
  fetched_at  BIGINT NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
