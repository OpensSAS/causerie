-- Travail d'équipe : messages programmés, rappels, sondages, invitations par lien.

-- Messages programmés : envoyés automatiquement à l'heure choisie, au nom de leur auteur.
CREATE TABLE scheduled_messages (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  user_id BIGINT NOT NULL,
  room_id BIGINT NOT NULL,
  parent_id BIGINT NULL,          -- réponse dans un fil
  body TEXT NOT NULL,
  send_at BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  error VARCHAR(255) NOT NULL DEFAULT '', -- dernier échec d'envoi (canal archivé, plus membre…)
  KEY scheduled_due (send_at),
  KEY scheduled_user (user_id),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
  FOREIGN KEY (room_id) REFERENCES rooms(id) ON DELETE CASCADE,
  FOREIGN KEY (parent_id) REFERENCES messages(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Rappels : « rappelle-moi ce message demain à 9 h ».
CREATE TABLE reminders (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  user_id BIGINT NOT NULL,
  message_id BIGINT NOT NULL,
  remind_at BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  KEY reminders_due (remind_at),
  UNIQUE KEY reminders_unique (user_id, message_id),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
  FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Sondages : un message (la question) avec des choix.
CREATE TABLE polls (
  message_id BIGINT NOT NULL PRIMARY KEY,
  multiple BOOLEAN NOT NULL DEFAULT FALSE,   -- plusieurs choix possibles
  anonymous BOOLEAN NOT NULL DEFAULT FALSE,  -- seuls les totaux sont visibles
  closed_at BIGINT NULL,
  FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE poll_options (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  message_id BIGINT NOT NULL,
  position INT NOT NULL,
  label VARCHAR(200) NOT NULL,
  KEY poll_options_message (message_id, position),
  FOREIGN KEY (message_id) REFERENCES polls(message_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Votes : gardés même pour un sondage anonyme (un vote par personne), jamais montrés.
CREATE TABLE poll_votes (
  option_id BIGINT NOT NULL,
  user_id BIGINT NOT NULL,
  message_id BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (option_id, user_id),
  KEY poll_votes_message (message_id, user_id),
  FOREIGN KEY (option_id) REFERENCES poll_options(id) ON DELETE CASCADE,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Invitations par lien, créées par les administrateurs.
CREATE TABLE invites (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  token CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL,
  note VARCHAR(120) NOT NULL DEFAULT '',
  email_domains VARCHAR(1024) NOT NULL DEFAULT '', -- vide : toute adresse
  room_ids VARCHAR(1024) NOT NULL DEFAULT '',      -- canaux rejoints à l'inscription (JSON)
  max_uses INT NULL,                               -- NULL : illimité
  uses INT NOT NULL DEFAULT 0,
  expires_at BIGINT NULL,
  revoked BOOLEAN NOT NULL DEFAULT FALSE,
  created_by BIGINT NULL,
  created_at BIGINT NOT NULL,
  UNIQUE KEY invites_token (token),
  FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Adresse email saisie par la personne elle-même (invitation) : non vérifiée,
-- donc jamais utilisée pour relier une identité SSO à ce compte.
ALTER TABLE users ADD COLUMN invite_id BIGINT NULL,
  ADD COLUMN email_verified BOOLEAN NOT NULL DEFAULT TRUE,
  ADD FOREIGN KEY (invite_id) REFERENCES invites(id) ON DELETE SET NULL;
