-- Réglages de l'instance, rangés par nom (JSON) : personnalisation (« branding »)…
CREATE TABLE site_settings (
  name  VARCHAR(64) CHARACTER SET ascii NOT NULL PRIMARY KEY,
  value MEDIUMTEXT NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
