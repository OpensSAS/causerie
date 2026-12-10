-- Favoris : conversations mises en avant par chacun dans sa barre latérale.
ALTER TABLE room_members ADD COLUMN favorite BOOLEAN NOT NULL DEFAULT FALSE;
