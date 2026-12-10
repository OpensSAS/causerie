-- Schéma initial de Causerie (MariaDB 10.6+ / MySQL 8+).
-- Horodatages en millisecondes depuis l'époque Unix.
-- Collation utf8mb4_unicode_ci : comparaisons insensibles à la casse et aux accents.

CREATE TABLE users (
  id            BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  username      VARCHAR(32) NOT NULL,
  display_name  VARCHAR(64) NOT NULL,
  password_hash VARCHAR(255) NOT NULL,
  role          VARCHAR(8) NOT NULL DEFAULT 'user',
  disabled      BOOLEAN NOT NULL DEFAULT FALSE,
  created_at    BIGINT NOT NULL,
  UNIQUE KEY users_username (username)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE sessions (
  token      CHAR(43) CHARACTER SET ascii COLLATE ascii_bin NOT NULL PRIMARY KEY,
  user_id    BIGINT NOT NULL,
  created_at BIGINT NOT NULL,
  last_seen  BIGINT NOT NULL,
  KEY sessions_user (user_id),
  CONSTRAINT sessions_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE rooms (
  id         BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  type       VARCHAR(8) NOT NULL,           -- public | private | dm
  name       VARCHAR(40) NULL,              -- NULL pour les messages directs
  topic      VARCHAR(250) NOT NULL DEFAULT '',
  dm_key     VARCHAR(48) CHARACTER SET ascii NULL,
  created_by BIGINT NULL,
  created_at BIGINT NOT NULL,
  UNIQUE KEY rooms_name (name),
  UNIQUE KEY rooms_dm_key (dm_key),
  CONSTRAINT rooms_creator_fk FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE room_members (
  room_id       BIGINT NOT NULL,
  user_id       BIGINT NOT NULL,
  role          VARCHAR(8) NOT NULL DEFAULT 'member',  -- owner | member
  last_read_id  BIGINT NOT NULL DEFAULT 0,
  marked_unread BOOLEAN NOT NULL DEFAULT FALSE,
  joined_at     BIGINT NOT NULL,
  PRIMARY KEY (room_id, user_id),
  KEY room_members_user (user_id),
  CONSTRAINT room_members_room_fk FOREIGN KEY (room_id) REFERENCES rooms(id) ON DELETE CASCADE,
  CONSTRAINT room_members_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE messages (
  id         BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  room_id    BIGINT NOT NULL,
  user_id    BIGINT NULL,
  parent_id  BIGINT NULL,
  body       TEXT NOT NULL,
  created_at BIGINT NOT NULL,
  edited_at  BIGINT NULL,
  KEY messages_room (room_id, parent_id, id),
  KEY messages_parent (parent_id, id),
  FULLTEXT KEY messages_body (body),
  CONSTRAINT messages_room_fk FOREIGN KEY (room_id) REFERENCES rooms(id) ON DELETE CASCADE,
  CONSTRAINT messages_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL,
  CONSTRAINT messages_parent_fk FOREIGN KEY (parent_id) REFERENCES messages(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE mentions (
  message_id BIGINT NOT NULL,
  user_id    BIGINT NOT NULL,
  PRIMARY KEY (message_id, user_id),
  KEY mentions_user (user_id, message_id),
  CONSTRAINT mentions_message_fk FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE,
  CONSTRAINT mentions_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE reactions (
  id         BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  message_id BIGINT NOT NULL,
  user_id    BIGINT NOT NULL,
  emoji      VARCHAR(32) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL,
  UNIQUE KEY reactions_unique (message_id, user_id, emoji),
  CONSTRAINT reactions_message_fk FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE,
  CONSTRAINT reactions_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE attachments (
  id          BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  message_id  BIGINT NULL,
  uploader_id BIGINT NOT NULL,
  filename    VARCHAR(200) NOT NULL,
  mime        VARCHAR(100) NOT NULL,
  size        BIGINT NOT NULL,
  stored_name CHAR(32) CHARACTER SET ascii NOT NULL,
  created_at  BIGINT NOT NULL,
  KEY attachments_message (message_id),
  CONSTRAINT attachments_message_fk FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE,
  CONSTRAINT attachments_uploader_fk FOREIGN KEY (uploader_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Appareils mobiles et de bureau enregistrés pour les notifications push.
CREATE TABLE push_devices (
  id         BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  user_id    BIGINT NOT NULL,
  platform   VARCHAR(8) NOT NULL,            -- apns | fcm
  token      VARCHAR(255) CHARACTER SET ascii NOT NULL,
  created_at BIGINT NOT NULL,
  last_seen  BIGINT NOT NULL,
  UNIQUE KEY push_devices_token (platform, token),
  KEY push_devices_user (user_id),
  CONSTRAINT push_devices_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
