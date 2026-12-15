-- Ce que la connexion SSO a donné (groupes reçus, équipes retenues), remis à la page avec la session :
-- « Mon profil » peut ainsi dire pourquoi une synchronisation n'a rien changé.
ALTER TABLE oidc_codes ADD COLUMN report TEXT NULL;
