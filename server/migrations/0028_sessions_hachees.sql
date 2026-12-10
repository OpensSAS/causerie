-- Les jetons de session ne sont plus gardés en clair : la colonne contient leur empreinte SHA-256.
-- Les sessions ouvertes restent valables (leur empreinte est calculée ici).
ALTER TABLE sessions MODIFY token CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL;
UPDATE sessions SET token = LOWER(SHA2(token, 256));
