-- Équipes et groupes ne font plus qu'un : une équipe est un ensemble de personnes (user_groups),
-- ajoutées à la main ou suivies depuis le SSO, que l'on invite dans des canaux (group_rooms)
-- et que l'on mentionne par son identifiant (@handle).
-- L'ancienne équipe, un canal « principal » (rooms.is_team) avec des canaux rattachés, disparaît :
-- chacune devient une équipe de ce nouveau genre, et son canal principal un canal ordinaire.

ALTER TABLE user_groups
  ADD COLUMN handle VARCHAR(32) NULL,
  ADD COLUMN legacy_room BIGINT NULL,
  ADD UNIQUE KEY user_groups_handle (handle);

-- Canal de l'équipe rejoint d'office (TRUE) ou seulement proposé à ses membres (FALSE).
ALTER TABLE group_rooms ADD COLUMN auto_join BOOLEAN NOT NULL DEFAULT TRUE;

-- Un groupe lié à une ancienne équipe faisait aussi rejoindre ses canaux « automatiques ».
INSERT IGNORE INTO group_rooms (group_id, room_id, auto_join)
SELECT gr.group_id, c.id, TRUE
FROM group_rooms gr
JOIN rooms t ON t.id = gr.room_id AND t.is_team
JOIN rooms c ON c.team_id = t.id AND c.auto_join;

-- Ancienne équipe déjà alimentée par un groupe : ce groupe devient l'équipe.
UPDATE user_groups g
JOIN (
  SELECT gr.room_id, MIN(gr.group_id) AS gid
  FROM group_rooms gr JOIN rooms r ON r.id = gr.room_id
  WHERE r.is_team
  GROUP BY gr.room_id
) x ON x.gid = g.id
SET g.legacy_room = x.room_id;

-- Les autres anciennes équipes : une équipe du même nom.
INSERT INTO user_groups (name, description, created_at, legacy_room)
SELECT IF(EXISTS(SELECT 1 FROM user_groups g WHERE g.name = r.name), CONCAT(LEFT(r.name, 48), ' (équipe)'), r.name),
       LEFT(r.topic, 250), r.created_at, r.id
FROM rooms r
WHERE r.is_team AND NOT EXISTS (SELECT 1 FROM user_groups g WHERE g.legacy_room = r.id);

-- Ses membres : ceux du canal principal (ceux venus d'un groupe y sont déjà par ce groupe).
INSERT IGNORE INTO group_members (group_id, user_id, source)
SELECT g.id, m.user_id, 'manual'
FROM user_groups g JOIN room_members m ON m.room_id = g.legacy_room
WHERE m.via_group = FALSE;

-- Ses canaux : l'ancien canal principal (rejoint d'office) et les canaux rattachés.
INSERT IGNORE INTO group_rooms (group_id, room_id, auto_join)
SELECT g.id, g.legacy_room, TRUE FROM user_groups g WHERE g.legacy_room IS NOT NULL;

INSERT IGNORE INTO group_rooms (group_id, room_id, auto_join)
SELECT g.id, r.id, r.auto_join
FROM user_groups g JOIN rooms r ON r.team_id = g.legacy_room;

ALTER TABLE user_groups DROP COLUMN legacy_room;

ALTER TABLE rooms
  DROP FOREIGN KEY rooms_team_fk,
  DROP KEY rooms_team,
  DROP COLUMN is_team,
  DROP COLUMN team_id,
  DROP COLUMN auto_join;
