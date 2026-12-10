-- Comptes invités (role = 'guest') : date de fin facultative ; passé cette date, plus de connexion.
ALTER TABLE users ADD COLUMN expires_at BIGINT NULL;

-- Lien d'invitation pour invités : crée des comptes invités, valables guest_days jours (NULL : sans fin).
ALTER TABLE invites
  ADD COLUMN guest BOOLEAN NOT NULL DEFAULT FALSE,
  ADD COLUMN guest_days INT NULL;
