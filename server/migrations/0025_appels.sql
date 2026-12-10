-- Appels vidéo (Jitsi) : le message qui annonce l'appel garde le nom de la salle de visio.
ALTER TABLE messages ADD COLUMN call_room VARCHAR(120) NULL;
