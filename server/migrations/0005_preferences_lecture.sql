-- Préférences personnelles, suivies d'un appareil à l'autre :
-- thème (system | light | dark), taille du texte (small | normal | large | xlarge),
-- accusés de lecture (true | false). Stockées en JSON.
ALTER TABLE users ADD COLUMN prefs VARCHAR(1000) NOT NULL DEFAULT '{}';

-- Accusés de lecture : dernier message vu par chaque membre. Contrairement à last_read_id,
-- ne recule jamais (« marquer non lu » ne fait pas disparaître un « Vu » déjà montré).
ALTER TABLE room_members ADD COLUMN seen_id BIGINT NOT NULL DEFAULT 0;
UPDATE room_members SET seen_id = last_read_id;
