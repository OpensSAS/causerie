-- Journal d'audit : actions d'administration et de sécurité.
CREATE TABLE audit_log (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  at BIGINT NOT NULL,
  user_id BIGINT NULL,
  action VARCHAR(60) NOT NULL,
  target VARCHAR(200) NOT NULL DEFAULT '',
  details TEXT NULL,
  KEY audit_at (at),
  KEY audit_action (action),
  CONSTRAINT audit_user_fk FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL
) CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;

-- Double authentification (codes à 6 chiffres, RFC 6238).
-- totp_secret : secret actif (base32) ; totp_pending : en cours d'activation ;
-- totp_recovery : empreintes SHA-256 des codes de secours non utilisés, séparées par des virgules.
ALTER TABLE users
  ADD COLUMN totp_secret VARCHAR(64) NULL,
  ADD COLUMN totp_pending VARCHAR(64) NULL,
  ADD COLUMN totp_recovery TEXT NULL,
  ADD COLUMN totp_last_step BIGINT NULL;
