-- Discussions : sous-conversations rattachées à un canal (ou à un message direct).
-- parent_id : salon d'origine ; title : nom libre affiché (le nom technique reste unique).
ALTER TABLE rooms
  ADD COLUMN parent_id BIGINT NULL,
  ADD COLUMN title VARCHAR(80) NULL,
  ADD KEY rooms_parent (parent_id),
  ADD CONSTRAINT rooms_parent_fk FOREIGN KEY (parent_id) REFERENCES rooms(id) ON DELETE SET NULL;

-- Message du salon d'origine qui annonce la discussion (affiché comme une carte).
ALTER TABLE messages
  ADD COLUMN discussion_id BIGINT NULL,
  ADD CONSTRAINT messages_discussion_fk FOREIGN KEY (discussion_id) REFERENCES rooms(id) ON DELETE SET NULL;
