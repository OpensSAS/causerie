-- Fichiers joints réservés par un message programmé : rattachés au message à l'envoi.
-- Tant qu'ils sont réservés, le ménage des fichiers orphelins ne les supprime pas.
ALTER TABLE attachments
  ADD COLUMN scheduled_id BIGINT NULL,
  ADD CONSTRAINT attachments_scheduled_fk FOREIGN KEY (scheduled_id) REFERENCES scheduled_messages(id) ON DELETE SET NULL;
