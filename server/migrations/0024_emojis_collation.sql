-- Les noms d'emoji sont en minuscules : une collation insensible à la casse suffit
-- (la collation binaire faisait lire les colonnes comme des octets).
ALTER TABLE custom_emojis CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
