-- Équipes : un canal principal (is_team) et des canaux rattachés (team_id).
-- Un canal « auto_join » est rejoint automatiquement par qui rejoint l'équipe.
ALTER TABLE rooms
  ADD COLUMN is_team BOOLEAN NOT NULL DEFAULT FALSE,
  ADD COLUMN team_id BIGINT NULL,
  ADD COLUMN auto_join BOOLEAN NOT NULL DEFAULT FALSE,
  ADD KEY rooms_team (team_id),
  ADD CONSTRAINT rooms_team_fk FOREIGN KEY (team_id) REFERENCES rooms(id) ON DELETE SET NULL;

-- Membre ajouté par un groupe : retiré quand il ne fait plus partie d'aucun groupe lié.
ALTER TABLE room_members ADD COLUMN via_group BOOLEAN NOT NULL DEFAULT FALSE;

-- Groupes d'utilisateurs, éventuellement liés à un groupe du SSO (sso_name).
CREATE TABLE user_groups (
  id          BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  name        VARCHAR(60) NOT NULL,
  description VARCHAR(250) NOT NULL DEFAULT '',
  sso_name    VARCHAR(190) NULL,
  created_at  BIGINT NOT NULL,
  UNIQUE KEY user_groups_name (name),
  UNIQUE KEY user_groups_sso (sso_name)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- source : manual (ajouté par un administrateur) ou sso (d'après le jeton à la connexion).
CREATE TABLE group_members (
  group_id BIGINT NOT NULL,
  user_id  BIGINT NOT NULL,
  source   VARCHAR(8) NOT NULL DEFAULT 'manual',
  PRIMARY KEY (group_id, user_id),
  KEY group_members_user (user_id),
  FOREIGN KEY (group_id) REFERENCES user_groups(id) ON DELETE CASCADE,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Canaux et équipes dont les membres du groupe font partie d'office.
CREATE TABLE group_rooms (
  group_id BIGINT NOT NULL,
  room_id  BIGINT NOT NULL,
  PRIMARY KEY (group_id, room_id),
  FOREIGN KEY (group_id) REFERENCES user_groups(id) ON DELETE CASCADE,
  FOREIGN KEY (room_id) REFERENCES rooms(id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
