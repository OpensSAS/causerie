-- Rôle « moderator » (9 caractères) dans un salon : owner | moderator | member.
ALTER TABLE room_members MODIFY role VARCHAR(16) NOT NULL DEFAULT 'member';
