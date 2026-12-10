-- Réactions avec un emoji personnalisé (« :nom: », jusqu'à 42 caractères).
ALTER TABLE reactions MODIFY emoji VARCHAR(48) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL;
