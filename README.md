# Causerie

Messagerie d'équipe auto-hébergée. Pas de licence payante, pas de fonction bridée.

- Canaux publics et privés, canaux d'annonces (seuls propriétaires et modérateurs publient), archivage.
- Messages directs à deux ou à plusieurs.
- Fils de discussion suivis, citations, réactions (sélecteur d'emojis complet), mentions.
- Éditeur visuel (barre d'outils, raccourcis Ctrl+B, Ctrl+I, Ctrl+K) : gras, italique, barré, listes, titres, citations, liens, code coloré. Les messages restent stockés en Markdown.
- Modification de ses messages (flèche ↑ pour le dernier) avec historique des versions, visible par l'auteur et les modérateurs.
- Brouillons synchronisés entre appareils ; accusés de lecture (« Vu par… »), désactivables.
- Thème clair, sombre ou automatique ; taille du texte réglable.
- Fichiers joints et galerie des fichiers de chaque salon ; aperçu des liens.
- Épingles par salon, messages « mis de côté », lien direct vers un message.
- Recherche avec filtres (auteur, période, avec fichier).
- Photos de profil et statuts ; notifications réglables par salon ; « marquer non lu à partir de ce message ».
- Rôles dans un canal : propriétaire, modérateur, membre.
- Connexion unique (SSO) OpenID Connect : Microsoft 365, Google Workspace, Keycloak, Authentik…
- Webhooks entrants (un outil publie dans un canal) et sortants (Causerie prévient un outil, qui peut répondre), gérés par les administrateurs.
- Serveur MCP : un assistant IA (Claude, Cursor…) lit et, si l'utilisateur l'autorise, écrit dans ses salons.
- Messages programmés, avec ou sans fichiers joints (envoi à l'heure choisie, modifiables jusque-là), et rappels sur un message.
- Sondages : un ou plusieurs choix, votes nominatifs ou anonymes, clôture par l'auteur ou un modérateur.
- Liens d'invitation : validité, nombre d'inscriptions, domaines email, canaux rejoints.
- Bots (comptes techniques avec jeton d'API) et commandes « / » reliées à un service externe.
- Sauvegarde et restauration en un clic (déménagement entre serveurs), export JSON d'un canal ou d'un compte (RGPD).
- Emails par SMTP, Microsoft 365 (API Graph) ou Gmail (API Gmail) : invitations, mot de passe oublié, confirmation d'adresse, résumé des mentions et messages directs manqués.
- Import depuis Rocket.Chat (export mongodump) : comptes avec leurs mots de passe, salons, messages, fils, réactions, fichiers.
- Import depuis Mattermost (export `mmctl`) et depuis Matrix (export d'un salon par Element).
- « Tout effacer » (conversations, comptes ou tout), avec sauvegarde préalable, pour repartir d'un Causerie neuf.
- GIF animés dans les messages (Giphy ou Klipy, au choix de l'administrateur).
- Synchronisation des équipes avec le SSO sans reconnexion : périodique ou à la demande (Keycloak, Casdoor, ou tout fournisseur par jeton de renouvellement).

| Partie | Technologie | Dossier |
|---|---|---|
| Serveur (API + temps réel) | Rust (axum, sqlx) | `server/` |
| Base de données | MariaDB 10.6+ ou MySQL 8 | — |
| Interface | Vue 3 + Vite | `app/` |
| Applications bureau et mobile | Tauri 2 (même interface Vue) | `app/src-tauri/` |

Le navigateur et les applications utilisent la même interface. Dans le navigateur, elle est servie par le serveur Causerie lui-même (session par cookie). Dans les applications, l'utilisateur saisit l'adresse du serveur à la connexion (session par jeton).

## Installer le serveur

### Préparer la base MariaDB

```sql
CREATE DATABASE causerie CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE USER 'causerie'@'%' IDENTIFIED BY 'un-mot-de-passe-solide';
GRANT ALL PRIVILEGES ON causerie.* TO 'causerie'@'%';
```

Les tables sont créées et mises à jour automatiquement au démarrage du serveur.

### Option A : Coolify (ou tout hôte Docker)

1. Dans Coolify, créez une ressource **MariaDB**, puis une application à partir de ce dépôt avec le **Dockerfile** à la racine.
2. Variables d'environnement de l'application :
   - `DATABASE_URL=mysql://causerie:MOT_DE_PASSE@HOTE_MARIADB:3306/causerie`
   - `SECURE_COOKIES=true` (Coolify sert l'application en HTTPS)
   - `REGISTRATION=closed` si seuls les administrateurs créent les comptes
3. Ajoutez un volume persistant monté sur `/data` (fichiers joints et clé de signature).
4. Port exposé : `3000`. Le contrôle de santé est `/healthz`.

### Option B : binaire natif (Linux)

```sh
# Compiler (sur le serveur ou une machine de même système)
cd app && npm ci && npm run build && cd ..
cd server && cargo build --release
```

Copiez `server/target/release/causerie` et le dossier `app/dist`, puis créez un fichier `.env` à côté du binaire, à partir de `server/.env.example` :

```ini
DATABASE_URL=mysql://causerie:MOT_DE_PASSE@127.0.0.1:3306/causerie
PORT=3000
DATA_DIR=/var/lib/causerie
WEB_DIR=/opt/causerie/web
SECURE_COOKIES=true
```

Exemple de service systemd (`/etc/systemd/system/causerie.service`) :

```ini
[Unit]
Description=Causerie
After=network.target mariadb.service

[Service]
User=causerie
WorkingDirectory=/opt/causerie
ExecStart=/opt/causerie/causerie
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Placez un reverse proxy HTTPS devant (Caddy, Nginx, Traefik). Il doit transmettre les WebSockets du chemin `/ws`.

### Premier démarrage

Ouvrez l'adresse du serveur : le premier compte créé devient administrateur, et le canal `#general` est créé automatiquement.

## Variables d'environnement

| Variable | Défaut | Rôle |
|---|---|---|
| `DATABASE_URL` | (obligatoire) | Connexion MariaDB/MySQL |
| `PORT` | `3000` | Port HTTP |
| `DATA_DIR` | `./data` | Fichiers joints et clé de signature des liens |
| `WEB_DIR` | `../app/dist` | Interface web compilée |
| `REGISTRATION` | `closed` | `open` : tout visiteur peut créer un compte. Fermé par défaut : les comptes viennent des administrateurs, des invitations ou du SSO. Le tout premier compte (l'administrateur) se crée toujours librement |
| `MAX_UPLOAD_MB` | `50` | Taille maximale d'un fichier joint |
| `SECURE_COOKIES` | automatique | Cookie réservé au HTTPS. Activé tout seul quand `PUBLIC_URL` commence par `https://` ; `true` ou `false` pour forcer |
| `SESSION_DAYS` | `30` | Durée d'une session inactive |
| `ALLOWED_ORIGINS` | (vide) | Autres origines autorisées à appeler l'API, séparées par des virgules |
| `LOG_LEVEL` | `info` | Niveau du journal du serveur : `error`, `warn`, `info`, `debug` ou `trace`. `debug` détaille chaque connexion SSO (contenu des jetons reçus compris) : à n'activer que le temps d'un diagnostic |
| `LINK_PREVIEWS` | `true` | Aperçus de liens. Le serveur lit la page partagée (le site voit l'IP du serveur, jamais celle des utilisateurs). Les adresses internes et privées sont refusées. `false` pour couper |
| `PUBLIC_URL` | (déduite de la requête) | Adresse publique, ex. `https://chat.exemple.fr`. Recommandée derrière un proxy : sert aux retours SSO, à OAuth/MCP et aux webhooks |
| `OIDC_ISSUER` | (vide : réglage dans l'administration) | Adresse du fournisseur d'identité, ex. `https://login.microsoftonline.com/<tenant>/v2.0` |
| `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET` | — | Identifiants de l'application déclarée chez le fournisseur |
| `OIDC_NAME` | `SSO` | Texte du bouton : « Se connecter avec … » |
| `OIDC_SCOPES` | `openid email profile` | Informations demandées |
| `OIDC_ALLOWED_DOMAINS` | (vide : tous) | Domaines email acceptés, ex. `exemple.fr,exemple.org` |
| `OIDC_AUTO_CREATE` | `true` | Crée le compte à la première connexion. `false` : seuls les comptes existants (reliés par leur email) |
| `OIDC_TRUST_EMAIL` | `false` | `true` pour accepter l'email sans la mention « vérifié » (Microsoft Entra ne l'envoie pas). Seulement pour un fournisseur de confiance |
| `PUBLIC_URL` | (vide) | Adresse publique du site, utilisée dans les liens des emails, ex. `https://chat.exemple.fr`. Obligatoire pour envoyer des emails si l'adresse du site n'est pas réglée dans Administration › Emails |
| `MAIL_PROVIDER` | (vide : réglage dans l'administration) | `smtp`, `graph` (Microsoft 365) ou `gmail`. Défini, il remplace le réglage de l'écran Administration › Emails |
| `MAIL_FROM`, `MAIL_FROM_NAME` | — | Adresse et nom de l'expéditeur |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURITY`, `SMTP_USERNAME`, `SMTP_PASSWORD` | port `587`, `starttls` | SMTP. `SMTP_SECURITY` : `starttls`, `tls` (port 465) ou `none` |
| `GRAPH_TENANT_ID`, `GRAPH_CLIENT_ID`, `GRAPH_CLIENT_SECRET` | — | Microsoft 365 : application Entra avec la permission d'application `Mail.Send` |
| `GMAIL_SERVICE_ACCOUNT` | — | Gmail : clé JSON du compte de service (contenu ou chemin du fichier), avec délégation au niveau du domaine |

Les applications Tauri sont autorisées d'office.

### Connexion unique (SSO)

Le SSO se règle dans **Administration › SSO** : adresse du fournisseur (avec un bouton « Tester »), identifiant et secret client, texte du bouton, domaines autorisés. Les réglages sont gardés dans la base ; le secret n'est jamais réaffiché. Si les variables `OIDC_*` sont définies, elles ont la priorité et l'écran passe en lecture seule.

Chez le fournisseur, déclarez une application web avec l'adresse de retour `https://<votre-serveur>/api/auth/sso/callback`. À la première connexion :

1. si l'identité est déjà connue, c'est le même compte ;
2. sinon, un compte existant avec la même adresse email vérifiée est relié (renseignez l'email des comptes existants dans Administration › Comptes) ;
3. sinon, le compte est créé (si `OIDC_AUTO_CREATE` le permet et que le domaine est autorisé). Il n'a pas de mot de passe.

### Assistants IA (MCP)

Adresse à donner à l'assistant : `https://<votre-serveur>/mcp`. L'assistant s'enregistre seul, puis l'utilisateur l'autorise dans Causerie en choisissant « lecture seule » ou « lecture et écriture ». L'accès se limite aux salons dont l'utilisateur est membre et se retire dans « Mon profil › Assistants IA ».

Outils : `list_rooms`, `read_messages`, `read_thread`, `search_messages`, et avec l'écriture `post_message`, `add_reaction`.

### Webhooks

Administration › Webhooks.
- **Entrant** : un outil publie dans un canal par `POST https://<votre-serveur>/api/hooks/<jeton>` avec `{"text": "…"}` (champs facultatifs : `username`, `threadId`).
- **Sortant** : à chaque message d'un canal (ou seulement ceux qui commencent par un mot déclencheur), Causerie envoie un `POST` JSON à l'adresse choisie, signé dans l'en-tête `X-Causerie-Signature: sha256=<hex>` (HMAC-SHA256 du corps avec le secret du webhook). Si l'outil répond `{"text": "…"}`, la réponse est publiée dans le canal.

### Invitations

Administration › Invitations. Le lien `https://<votre-serveur>/?invite=<jeton>` ouvre un formulaire d'inscription, même si l'inscription libre est fermée. On règle la durée de validité, le nombre d'inscriptions, les canaux rejoints et, au besoin, les domaines email acceptés.

Si l'envoi d'emails est réglé, on peut aussi saisir des adresses : chacune reçoit une invitation personnelle (une seule inscription, adresse imposée et confirmée d'office). Avec un lien partagé, l'adresse saisie reçoit un lien de confirmation. Sans envoi d'emails, Causerie ne peut pas vérifier l'adresse saisie : le filtre par domaine évite les erreurs mais ne protège pas d'une personne malveillante qui aurait le lien. Une adresse non confirmée ne sert jamais à relier un compte à une connexion SSO, ni à recevoir un lien « mot de passe oublié ».

### Bots et commandes « / »

Administration › Bots et commandes.
- **Bot** : un compte sans mot de passe. Son jeton (`cbot_…`, affiché une seule fois) s'utilise dans l'en-tête `Authorization: Bearer <jeton>` sur toute l'API et le temps réel. Le bot agit dans les canaux dont il est membre. Ses messages portent la mention BOT et ne déclenchent pas les webhooks sortants.
- **Commande** : quand quelqu'un tape `/meteo Paris`, Causerie envoie `POST` à l'adresse du service, avec `{"command": "/meteo", "text": "Paris", "user": {…}, "room": {…}, "parentId": …}`, signé comme les webhooks sortants. Le service répond `{"text": "…", "visibility": "public"}` pour publier dans le canal, ou `"private"` (par défaut) pour une réponse visible de la seule personne. Le format Slack `"response_type": "in_channel"` est aussi accepté. Délai de réponse : 10 secondes.

### Messages programmés et rappels

L'horloge de la zone de saisie envoie le message plus tard. On les retrouve, modifie ou annule dans « Programmés et rappels » (barre latérale). Les fichiers joints partent avec le message (ils sont réservés jusque-là et ne sont pas effacés par le ménage des fichiers abandonnés). Un rappel (menu « … » d'un message) arrive dans la conversation avec soi-même, signé « Rappels ». Le serveur vérifie les échéances toutes les 15 secondes.

### Emails

Administration › Emails (ou les variables `MAIL_*`, qui ont alors la priorité). Trois façons d'envoyer :
- **SMTP** : tout hébergeur de messagerie (OVH, Office 365 en SMTP, Brevo…).
- **Microsoft 365 (API Graph)** : dans Microsoft Entra, inscrire une application, lui donner la permission d'**application** `Mail.Send` (Microsoft Graph) avec le consentement administrateur, créer un secret. L'expéditeur doit être une boîte de l'organisation.
- **Gmail (API Gmail)** : dans Google Cloud, créer un compte de service et sa clé JSON ; dans la console Google Workspace, lui accorder la délégation au niveau du domaine avec le champ `https://www.googleapis.com/auth/gmail.send`.

Le bouton « Envoyer un email de test » vérifie le réglage. Emails envoyés :
- **invitations** (Administration › Invitations, adresses séparées par des virgules) ;
- **mot de passe oublié** (page de connexion) : lien valable une heure, seulement vers une adresse confirmée ; il ferme toutes les sessions ;
- **confirmation d'adresse** quand quelqu'un saisit ou change son adresse (Mon profil) ; les adresses données par un administrateur ou par le SSO sont confirmées d'office ;
- **messages manqués** : une personne sans fenêtre Causerie ouverte reçoit le résumé de ses mentions et messages directs non lus, après le délai choisi dans son profil (15 min par défaut, 1 h, 4 h, 1 jour ou jamais).

Les secrets (mot de passe SMTP, secret Microsoft, clé Google) sont gardés dans la base et ne sont jamais renvoyés par l'API.

### Import depuis Rocket.Chat

Administration › Sauvegarde › Importer depuis Rocket.Chat, **sur un Causerie neuf** (aucun message) :
1. sur le serveur Rocket.Chat : `mongodump --db rocketchat --out export` (sans `--gzip`), puis `tar -cf rocketchat.tar export` ;
2. installer Causerie, créer le premier compte **avec le même identifiant** que votre compte Rocket.Chat (il y sera relié) ;
3. déposer `rocketchat.tar`. L'import se fait en une seule transaction : en cas d'erreur, rien n'est importé.

Sont repris : comptes (nom, adresse, rôle administrateur, comptes désactivés, bots), mots de passe (Rocket.Chat stocke bcrypt ; Causerie les convertit au format Argon2 à la première connexion), canaux, groupes privés, messages directs, membres avec leurs rôles et leur position de lecture, messages, fils, réactions, épingles, favoris, mentions, et les fichiers joints stockés dans la base (« GridFS », le stockage par défaut). Ne sont pas repris : messages système (« X a rejoint »), livechat, avatars, réglages. Les fichiers stockés ailleurs (disque du serveur, S3) ne sont pas dans l'export : le message porte « (fichier non récupéré : nom) ». Les identifiants et noms de salons incompatibles sont adaptés (accents, espaces) et listés dans le compte rendu. Les comptes sans mot de passe Rocket.Chat (LDAP, connexion externe) en obtiennent un par « Mot de passe oublié » ou par un administrateur.

### Import depuis Mattermost

Administration › Sauvegarde › Importer depuis Mattermost, **sur un Causerie neuf** (aucun message ; « Tout effacer » sert à cela) :

1. sur le serveur Mattermost : `mmctl export create` (sur les anciennes versions, ajouter `--attachments`), puis `mmctl export list` et `mmctl export download <nom>.zip` ;
2. déposer l'archive `.zip`. Sont repris : comptes, canaux publics et privés avec leurs membres, messages directs et de groupe, messages, fils, réactions, épingles, fichiers joints.

Mattermost n'exporte pas les mots de passe : les comptes créés passent par « Mot de passe oublié » (leur adresse email est reprise), le SSO, ou l'administrateur.

### Import d'un salon Matrix (Element)

Administration › Sauvegarde › Importer un salon Matrix. Dans Element : Informations du salon › Exporter la discussion, format **JSON**, « Depuis le début », « Inclure les pièces jointes ». Déposer le `.zip` obtenu (ou le `.json` seul).

Chaque import crée un canal privé, sur un Causerie neuf ou déjà utilisé. Une personne est reliée au compte Causerie de même identifiant (`@marie:serveur` → `marie`), sinon un compte sans mot de passe est créé. Element nomme les pièces jointes d'après leur nom et leur date : Causerie les retrouve par dossier, début du nom et extension, dans l'ordre des messages.

### Synchronisation des équipes avec le SSO

Administration › SSO › Synchronisation des équipes : fréquence (jamais, 15 min, 1 h, 6 h, 1 jour) et bouton « Synchroniser tout le monde maintenant ». Trois méthodes :

- **Keycloak** : API d'administration avec le compte de service du client. Dans Keycloak, sur le client : activer « Service accounts roles », puis Service account roles › Assign role › client `realm-management` › `view-users` ;
- **Casdoor** : API `get-user` avec l'identifiant et le secret de l'application, sans réglage ;
- **tout fournisseur** : jeton de renouvellement gardé à la connexion (ajouter `offline_access` aux portées). Ne couvre que les personnes connectées par le SSO depuis l'activation.

« Automatique » reconnaît Keycloak et Casdoor à l'adresse du fournisseur, et se rabat sur le jeton de renouvellement si l'API refuse l'accès. Le journal du serveur dit pour chaque passe ce qui a changé et pourquoi un compte n'a pas été synchronisé (`LOG_LEVEL=debug` pour les réponses brutes).

### GIF

Administration › GIF : choisir Giphy ou Klipy et coller une clé d'API (créée chez le fournisseur). Leurs conditions imposent que la recherche et l'affichage partent de l'appareil de chacun : Causerie ne relaie ni ne copie les GIF, le fournisseur voit donc l'adresse IP des personnes. Un GIF est envoyé sous la forme de son adresse, affichée comme une image.

### Sauvegarde, restauration, export

Administration › Sauvegarde, réservé aux administrateurs.
- **Sauvegarder maintenant** crée une archive `.tar` dans `DATA_DIR/backups` : toute la base (format JSON, une table par fichier), les fichiers joints et les photos de profil. L'archive contient des secrets (empreintes de mots de passe, secret SSO, jetons) : rangez-la en lieu sûr. Pour une sauvegarde automatique, planifiez plutôt la sauvegarde de MariaDB et du dossier `DATA_DIR` chez votre hébergeur.
- **Restaurer** remplace toutes les données (on tape `RESTAURER` pour confirmer). Tout le monde est déconnecté puis retrouve l'état de l'archive. L'archive doit venir de la même version de Causerie (même schéma de base).
- **Déménager** : sauvegarder et télécharger sur l'ancien serveur ; installer la même version sur le nouveau, créer le premier compte, puis « Déposer une archive » et la restaurer. Si un proxy est placé devant Causerie, autorisez des envois aussi gros que l'archive.
- **Export (RGPD)** : un canal (membres et messages) ou un compte (profil, préférences, messages, réactions) en JSON. Les fichiers joints sont listés mais pas inclus. L'export est effacé du serveur au bout d'un jour.

Les liens de téléchargement sont signés et valables 10 minutes.

## Développement

```sh
# Base de test
docker run -d --name causerie-mariadb -e MARIADB_ROOT_PASSWORD=... -e MARIADB_DATABASE=causerie \
  -e MARIADB_USER=causerie -e MARIADB_PASSWORD=... -p 3307:3306 mariadb:11

# Serveur (lit server/.env)
cd server && cargo run

# Interface avec rechargement à chaud (relaie /api et /ws vers le serveur)
cd app && API_URL=http://localhost:3000 npm run dev

# Application de bureau en développement
cd app && npx tauri dev
```

L'éditeur de messages utilise TipTap (licence MIT), d'où une interface d'environ 590 Ko (200 Ko compressés).

Pour `tauri dev`, ajoutez `ALLOWED_ORIGINS=http://localhost:5173` dans `server/.env`.

## Applications

- **Bureau (Windows, macOS, Linux)** : `cd app && npx tauri build`. Chaque système se compile sur lui-même. L'application ajoute une icône près de l'horloge (fermer la fenêtre ne quitte pas Causerie), une pastille de non-lus sur l'icône, des notifications système, une seule fenêtre ouverte à la fois et le lancement au démarrage (réglable dans « Mon profil »).
- **Android** : nécessite Android Studio (SDK et NDK). Notifications push via Firebase Cloud Messaging.
- **iOS** : nécessite un Mac avec Xcode et un compte Apple Developer. Notifications push via APNs.

Le serveur enverra les notifications push directement à Apple et Google, sans passerelle tierce.

## Licence

Causerie est un logiciel libre, © 2026 Opens SAS, distribué sous la licence
[GNU Affero General Public License, version 3](LICENSE) (AGPL-3.0).

En clair :

- vous pouvez l'utiliser, l'héberger, le modifier et le redistribuer librement, y compris dans un cadre professionnel ;
- vous devez conserver la mention de l'auteur et de la licence ;
- si vous le modifiez et que vous le distribuez, ou que vous le faites utiliser par d'autres à travers un réseau,
  vous devez publier votre version modifiée sous la même licence.

Ce résumé n'a pas de valeur juridique : seul le texte du fichier [LICENSE](LICENSE) fait foi. Les bibliothèques
utilisées par Causerie gardent leur propre licence.
