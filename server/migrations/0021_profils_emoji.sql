-- Fiche profil : fonction et présentation ; statut personnalisé : emoji et fin automatique.
ALTER TABLE users
  ADD COLUMN job_title VARCHAR(100) NOT NULL DEFAULT '',
  ADD COLUMN bio VARCHAR(500) NOT NULL DEFAULT '',
  ADD COLUMN status_emoji VARCHAR(64) NOT NULL DEFAULT '',
  ADD COLUMN status_until BIGINT NULL;

-- Emoji personnalisés (images envoyées par un administrateur), utilisés comme :nom:.
CREATE TABLE custom_emojis (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  name VARCHAR(40) NOT NULL UNIQUE,
  file VARCHAR(80) NOT NULL,
  created_by BIGINT NULL,
  created_at BIGINT NOT NULL,
  CONSTRAINT custom_emojis_user_fk FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
