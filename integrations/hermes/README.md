# Causerie pour Hermes Agent

Ce dossier contient un connecteur (« plugin de plateforme ») qui permet à
[Hermes Agent](https://hermes-agent.nousresearch.com) de discuter dans Causerie, comme il le fait
dans Telegram ou Mattermost. Aucune modification de Hermes ni de Causerie n'est nécessaire.

## Ce que fait le connecteur

- Hermes répond aux **messages directs** qu'on lui envoie.
- Dans un **canal**, il répond quand on le mentionne (`@hermes …`). La réponse part dans un fil
  sous le message, pour ne pas encombrer le canal.
- Dans un **fil** existant, il répond dans ce fil.
- Il affiche « écrit… » pendant qu'il réfléchit, reçoit les fichiers joints et peut en envoyer.
- Les tâches planifiées de Hermes peuvent publier dans un canal de Causerie.

Hermes n'entend que les salons dont son compte bot est membre.

## Installation

1. **Créer le bot dans Causerie** : Administration › Bots et commandes › nouveau bot (par exemple
   `hermes`). Choisir les canaux qu'il rejoint. Copier son jeton `cbot_…` : il n'est affiché
   qu'une fois.
2. **Copier le dossier `causerie`** de ce dépôt dans le dossier des plugins de Hermes :
   `~/.hermes/plugins/causerie/` (il doit contenir `plugin.yaml`, `adapter.py`, `__init__.py`).
3. **Renseigner les réglages** dans `~/.hermes/.env` :

   ```
   CAUSERIE_URL=https://chat.exemple.fr
   CAUSERIE_TOKEN=cbot_…
   CAUSERIE_ALLOWED_USERS=alice,bob
   ```

4. **Activer le plugin et relancer la passerelle** de Hermes (`hermes plugins enable causerie-platform`,
   puis redémarrage de la passerelle). Causerie apparaît alors dans la liste des connecteurs.

## Réglages

| Variable | Rôle |
|---|---|
| `CAUSERIE_URL` | Adresse du serveur Causerie. Obligatoire. |
| `CAUSERIE_TOKEN` | Jeton du bot. Obligatoire. |
| `CAUSERIE_ALLOWED_USERS` | Identifiants de connexion autorisés à parler à Hermes, séparés par des virgules. |
| `CAUSERIE_ALLOW_ALL_USERS` | `true` : toute personne qui peut écrire au bot peut piloter Hermes. À éviter. |
| `CAUSERIE_REQUIRE_MENTION` | `false` : Hermes répond à tous les messages des canaux où il est. `true` par défaut. |
| `CAUSERIE_FREE_RESPONSE_CHANNELS` | Numéros des canaux où il répond sans mention, séparés par des virgules. |
| `CAUSERIE_REPLY_MODE` | `thread` (par défaut) ou `channel` pour répondre directement dans le canal. |
| `CAUSERIE_HOME_CHANNEL` | Numéro du canal qui reçoit les tâches planifiées. |

Le numéro d'un canal est celui qui figure dans son adresse dans Causerie.

## Sécurité

Hermes peut exécuter des commandes et lire des fichiers sur la machine où il tourne. Limitez qui
peut lui parler avec `CAUSERIE_ALLOWED_USERS`. L'identité transmise à Hermes est l'identifiant de
connexion, qu'une personne ne peut pas modifier elle-même dans Causerie.

## Dépannage

Le connecteur écrit dans le journal de la passerelle de Hermes, préfixe `Causerie:`.

- `rejected the bot token` : le jeton est faux, a été remplacé, ou le bot est désactivé. Le
  connecteur s'arrête au lieu de réessayer en boucle : corriger `CAUSERIE_TOKEN` puis relancer.
- `real-time error … reconnecting` : coupure réseau, la reconnexion est automatique.
- Hermes ne répond pas dans un canal : le bot en est-il membre, et l'a-t-on mentionné ?

## État des essais

Le connecteur a été essayé contre un serveur Causerie réel, avec une doublure de Hermes (29
vérifications : mentions, fils, messages directs, fichiers, coupures, jeton refusé). Il n'a pas
encore tourné dans un vrai Hermes.
