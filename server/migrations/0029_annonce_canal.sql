-- Annonce d'un canal : bandeau affiché en haut du canal (infos liées au sujet traité).
ALTER TABLE rooms ADD COLUMN announcement VARCHAR(1000) NOT NULL DEFAULT '';
