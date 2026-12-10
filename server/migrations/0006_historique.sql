-- Historique des modifications : chaque version remplacée d'un message.
CREATE TABLE message_edits (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  message_id BIGINT NOT NULL,
  body TEXT NOT NULL,
  created_at BIGINT NOT NULL, -- date à laquelle cette version a été écrite
  replaced_at BIGINT NOT NULL, -- date à laquelle elle a été remplacée
  INDEX (message_id),
  FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
);
