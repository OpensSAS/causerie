-- Brouillons : le texte commencé dans une conversation (ou un fil), suivi d'un appareil à l'autre.
CREATE TABLE drafts (
  user_id BIGINT NOT NULL,
  room_id BIGINT NOT NULL,
  parent_id BIGINT NOT NULL DEFAULT 0, -- 0 : la conversation elle-même, sinon le fil
  body TEXT NOT NULL,
  updated_at BIGINT NOT NULL,
  PRIMARY KEY (user_id, room_id, parent_id),
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
  FOREIGN KEY (room_id) REFERENCES rooms(id) ON DELETE CASCADE
);
