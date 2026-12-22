"""Connecteur Causerie pour Hermes Agent : API REST + temps réel (WebSocket), via aiohttp.

Hermes se connecte à Causerie avec le jeton d'un compte « bot » (Administration › Bots et
commandes). Il répond aux messages directs, et dans les canaux quand on le mentionne.

Réglages, par variables d'environnement ou ``platforms.causerie.extra`` dans config.yaml
(``extra`` l'emporte) :

- ``CAUSERIE_URL`` / ``url`` : adresse du serveur, par exemple https://chat.exemple.fr
- ``CAUSERIE_TOKEN`` / ``token`` : jeton du bot (``cbot_…``)
- ``CAUSERIE_ALLOWED_USERS`` : identifiants autorisés à parler à Hermes, séparés par des virgules
- ``CAUSERIE_ALLOW_ALL_USERS`` : ``true`` pour autoriser tout le monde
- ``CAUSERIE_REQUIRE_MENTION`` / ``require_mention`` : dans un canal, ne répondre que si le bot
  est mentionné (``true`` par défaut)
- ``CAUSERIE_FREE_RESPONSE_CHANNELS`` / ``free_response_channels`` : numéros des canaux où le
  bot répond sans mention
- ``CAUSERIE_REPLY_MODE`` / ``reply_mode`` : ``thread`` (par défaut, la réponse part dans un fil
  sous le message) ou ``channel`` (la réponse part dans le canal)
- ``CAUSERIE_HOME_CHANNEL`` : numéro du canal qui reçoit les tâches planifiées
- ``CAUSERIE_HISTORY_LIMIT`` / ``history_limit`` : dans un canal, nombre de messages récents joints
  à la demande pour donner le contexte (30 par défaut, 0 pour ne rien joindre)

L'identité transmise à Hermes est l'identifiant de connexion (``alice``), qu'une personne ne
peut pas changer elle-même dans Causerie.
"""

from __future__ import annotations

import asyncio
import json
import logging
import mimetypes
import random
import re
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from gateway.config import Platform, PlatformConfig
from gateway.platforms._shared import extra_or_secret, get_scoped_secret, seed_extra_from_env
from gateway.platforms.base import BasePlatformAdapter, SendResult
from gateway.platforms.event import MessageEvent, MessageType

logger = logging.getLogger(__name__)

PLATFORM = "causerie"
MAX_MESSAGE_LENGTH = 10_000  # limite de Causerie pour un message
MAX_ATTACHMENTS_IN = 10
MAX_DOWNLOAD_BYTES = 25 * 1024 * 1024
RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY, RECONNECT_JITTER = 2.0, 60.0, 0.2
SEEN_MAX = 2000  # messages récents mémorisés (doublons, racine des fils)
CLOSE_SESSION_ENDED = 4001  # code de fermeture de Causerie : jeton refusé ou session terminée
HISTORY_DEFAULT, HISTORY_MAX = 30, 100  # messages de contexte joints à une demande faite dans un canal
HISTORY_BODY_MAX, HISTORY_TOTAL_MAX = 600, 8000  # caractères : par message, et pour tout le contexte
POINTERS_MAX = 500  # conversations dont on retient le dernier message déjà transmis
_TRUTHY_OFF = {"false", "0", "no", "non"}

_Metadata = Optional[Dict[str, Any]]

_PLATFORM_HINT = (
    "You are chatting inside Causerie, a team messaging app. Causerie renders standard Markdown: "
    "bold, italic, lists, links, quotes, code blocks and tables. People are mentioned with "
    "@username. Keep answers concise. You can send files: include MEDIA:/absolute/path/to/file "
    "in your response and it is uploaded as an attachment."
)


def _url_and_token(config: Any) -> Tuple[str, str]:
    extra = getattr(config, "extra", None) or {}
    url = (extra_or_secret(extra, "url", "CAUSERIE_URL") or "").strip().rstrip("/")
    token = (extra_or_secret(extra, "token", "CAUSERIE_TOKEN") or "").strip()
    return url, token


def _id_set(raw: Any) -> set:
    if isinstance(raw, (list, tuple, set)):
        return {str(x).strip() for x in raw if str(x).strip()}
    return {x.strip() for x in str(raw or "").split(",") if x.strip()}


def check_requirements() -> bool:
    """Vérification passive : aiohttp est-il présent ?"""
    try:
        import aiohttp  # noqa: F401
        return True
    except ImportError:
        logger.warning("Causerie: aiohttp not installed")
        return False


def validate_config(config: Any) -> bool:
    url, token = _url_and_token(config)
    if not url:
        logger.debug("Causerie: CAUSERIE_URL not set")
        return False
    if not token:
        logger.debug("Causerie: CAUSERIE_TOKEN not set")
        return False
    return True


def is_connected(config: Any) -> bool:
    return validate_config(config)


class CauserieAdapter(BasePlatformAdapter):
    """Un compte bot de Causerie : écoute le temps réel, répond par l'API."""

    MAX_MESSAGE_LENGTH = MAX_MESSAGE_LENGTH

    def __init__(self, config: PlatformConfig):
        super().__init__(config, Platform(PLATFORM))
        self._base_url, self._token = _url_and_token(config)
        extra = config.extra or {}
        self._reply_mode = str(extra_or_secret(extra, "reply_mode", "CAUSERIE_REPLY_MODE", "thread") or "thread").strip().lower()
        self._session: Any = None  # aiohttp.ClientSession
        self._ws: Any = None
        self._ws_task: Optional[asyncio.Task] = None
        self._closing = False
        self._bot_id: Optional[int] = None
        self._bot_username = ""
        self._rooms: Dict[str, Dict[str, Any]] = {}  # numéro de salon -> {"type", "name"}
        self._seen: Dict[str, Optional[str]] = {}  # message -> racine de son fil (None : hors fil)
        try:
            limit = int(str(extra_or_secret(extra, "history_limit", "CAUSERIE_HISTORY_LIMIT", HISTORY_DEFAULT)).strip())
        except ValueError:
            logger.warning("Causerie: CAUSERIE_HISTORY_LIMIT is not a number, using %d", HISTORY_DEFAULT)
            limit = HISTORY_DEFAULT
        self._history_limit = max(0, min(limit, HISTORY_MAX))
        self._delivered: Dict[str, int] = {}  # conversation (fil ou salon) -> dernier message transmis à Hermes

    # --- API REST ---

    def _headers(self) -> Dict[str, str]:
        return {"Authorization": f"Bearer {self._token}"}

    async def _api(self, method: str, path: str, payload: Optional[dict] = None) -> Tuple[int, Any]:
        """Appelle l'API ; renvoie (code HTTP, JSON ou texte d'erreur). Code 0 : pas de réponse."""
        import aiohttp
        if not self._session:
            return 0, "session not started"
        try:
            async with self._session.request(
                method, f"{self._base_url}/api{path}", json=payload, headers=self._headers()) as resp:
                try:
                    data = await resp.json(content_type=None)
                except (ValueError, aiohttp.ContentTypeError):
                    data = (await resp.text())[:300]
                if resp.status >= 400:
                    logger.warning("Causerie: %s %s -> HTTP %s: %s", method, path, resp.status, str(data)[:200])
                return resp.status, data
        except (aiohttp.ClientError, asyncio.TimeoutError) as exc:
            logger.warning("Causerie: %s %s failed: %s", method, path, exc)
            return 0, str(exc)

    @staticmethod
    def _error_text(status: int, data: Any) -> str:
        if isinstance(data, dict) and data.get("error"):
            return f"HTTP {status}: {data['error']}"
        return f"HTTP {status}: {str(data)[:200]}" if status else f"no response: {str(data)[:200]}"

    async def _load_rooms(self) -> None:
        status, data = await self._api("GET", "/rooms")
        if status == 200 and isinstance(data, dict):
            self._rooms = {}
            for room in data.get("rooms") or []:
                self._remember_room(room)

    def _remember_room(self, room: Dict[str, Any]) -> None:
        if room.get("id") is not None:
            self._rooms[str(room["id"])] = {"type": room.get("type") or "public", "name": room.get("name") or ""}

    async def _room(self, room_id: str) -> Dict[str, Any]:
        if room_id not in self._rooms:
            await self._load_rooms()
        return self._rooms.get(room_id) or {"type": "public", "name": room_id}

    @staticmethod
    def _chat_type(room_type: str) -> str:
        return {"dm": "dm", "private": "group"}.get(room_type, "channel")

    # --- Connexion ---

    async def connect(self, *, is_reconnect: bool = False) -> bool:
        import aiohttp
        if not self._base_url or not self._token:
            logger.warning("Causerie: CAUSERIE_URL or CAUSERIE_TOKEN not configured")
            return False
        self._closing = False
        self._session = aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=30))
        status, data = await self._api("GET", "/me")
        if status != 200 or not isinstance(data, dict) or not data.get("user"):
            if status in {401, 403}:
                self._set_fatal_error(
                    "causerie_auth_error",
                    "Causerie rejected the bot token. Check CAUSERIE_TOKEN (Administration > Bots et commandes).",
                    retryable=False)
            logger.error("Causerie: cannot reach %s (%s)", self._base_url, self._error_text(status, data))
            await self._close_session()
            return False
        me = data["user"]
        self._bot_id, self._bot_username = me.get("id"), me.get("username") or ""
        if not me.get("bot"):
            logger.warning("Causerie: the token belongs to @%s, which is not a bot account", self._bot_username)
        await self._load_rooms()
        self._ws_task = asyncio.create_task(self._ws_loop())
        self._mark_connected()
        logger.info("Causerie: connected to %s as @%s (%d rooms)", self._base_url, self._bot_username, len(self._rooms))
        return True

    async def _close_session(self) -> None:
        if self._session and not self._session.closed:
            await self._session.close()
        self._session = None

    async def disconnect(self) -> None:
        self._closing = True
        if self._ws_task and not self._ws_task.done():
            self._ws_task.cancel()
            try:
                await self._ws_task
            except (asyncio.CancelledError, Exception):
                pass
        self._ws_task = None
        if self._ws is not None:
            await self._ws.close()
            self._ws = None
        await self._close_session()
        self._mark_disconnected()
        logger.info("Causerie: disconnected")

    # --- Temps réel ---

    async def _ws_loop(self) -> None:
        delay = RECONNECT_BASE_DELAY
        while not self._closing:
            try:
                fatal = await self._ws_listen()
                if fatal:
                    self._set_fatal_error(
                        "causerie_auth_error",
                        "Causerie closed the real-time connection: the bot token is invalid, was replaced, "
                        "or the bot account is disabled. Check CAUSERIE_TOKEN.", retryable=False)
                    logger.error("Causerie: real-time connection refused (token rejected), not reconnecting")
                    return
                delay = RECONNECT_BASE_DELAY
            except asyncio.CancelledError:
                return
            except Exception as exc:
                if self._closing:
                    return
                logger.warning("Causerie: real-time error: %s, reconnecting in %.0fs", exc, delay)
            if self._closing:
                return
            await asyncio.sleep(delay + delay * RECONNECT_JITTER * random.random())
            delay = min(delay * 2, RECONNECT_MAX_DELAY)

    async def _ws_listen(self) -> bool:
        """Une session temps réel. Renvoie True si Causerie a refusé le jeton."""
        import aiohttp
        ws_url = re.sub(r"^http", "ws", self._base_url) + "/ws"
        logger.debug("Causerie: opening %s", ws_url)
        # Causerie envoie un ping toutes les 30 s : au-delà de 75 s de silence, la liaison est morte.
        self._ws = await self._session.ws_connect(ws_url, receive_timeout=75.0)
        await self._ws.send_json({"type": "auth", "token": self._token})
        try:
            async for raw in self._ws:
                if self._closing:
                    return False
                if raw.type == aiohttp.WSMsgType.TEXT:
                    try:
                        event = json.loads(raw.data)
                    except (json.JSONDecodeError, TypeError):
                        continue
                    try:
                        await self._handle_event(event)
                    except Exception:
                        logger.exception("Causerie: failed to handle event %s", event.get("type"))
                elif raw.type in {aiohttp.WSMsgType.ERROR, aiohttp.WSMsgType.CLOSE, aiohttp.WSMsgType.CLOSED}:
                    break
            code = self._ws.close_code
            logger.info("Causerie: real-time connection closed (code %s)", code)
            return code == CLOSE_SESSION_ENDED
        finally:
            ws, self._ws = self._ws, None
            if ws is not None and not ws.closed:
                await ws.close()

    async def _handle_event(self, event: Dict[str, Any]) -> None:
        kind = event.get("type")
        if kind == "ready":
            logger.info("Causerie: real-time connection ready")
            await self._load_rooms()  # salons rejoints pendant une coupure
            return
        if kind == "room.updated" and isinstance(event.get("room"), dict):
            self._remember_room(event["room"])
            return
        if kind != "message.created" or not isinstance(event.get("message"), dict):
            return
        msg = event["message"]
        author = msg.get("user") or {}
        msg_id, room_id = str(msg.get("id") or ""), str(msg.get("roomId") or "")
        if not msg_id or not room_id or msg_id in self._seen:
            return
        parent = str(msg["parentId"]) if msg.get("parentId") else None
        self._remember_message(msg_id, parent)
        if author.get("id") is None or author.get("id") == self._bot_id:
            return  # message système ou propre message
        if author.get("bot"):
            logger.debug("Causerie: ignoring message %s from bot @%s", msg_id, author.get("username"))
            return

        room = await self._room(room_id)
        chat_type = self._chat_type(room["type"])
        text = msg.get("body") or ""
        if chat_type != "dm":
            mentioned = self._bot_id in (event.get("mentionedUserIds") or [])
            text = self._gate(room_id, text, mentioned)
            if text is None:
                return
        text = text.strip()

        # Fil : une réponse reste dans son fil ; en mode « thread », un message de canal ouvre le sien.
        thread_id = parent
        if not thread_id and chat_type != "dm" and self._reply_mode == "thread":
            thread_id = msg_id

        username = author.get("username") or str(author.get("id"))
        source = self.build_source(
            chat_id=room_id, chat_name=room["name"] or room_id, chat_type=chat_type,
            user_id=username, user_name=author.get("displayName") or username,
            thread_id=thread_id, message_id=msg_id)

        media_urls, media_types = await self._download_attachments(msg.get("attachments") or [])
        if text.startswith("/"):
            msg_type = MessageType.COMMAND
        elif any(m.startswith("image/") for m in media_types):
            msg_type = MessageType.PHOTO
        elif any(m.startswith("audio/") for m in media_types):
            msg_type = MessageType.VOICE
        elif media_types:
            msg_type = MessageType.DOCUMENT
        else:
            msg_type = MessageType.TEXT
        if not text and not media_urls:
            logger.debug("Causerie: message %s has no text and no usable attachment, ignored", msg_id)
            return
        if chat_type != "dm" and msg_type != MessageType.COMMAND:
            context = await self._history(room_id, room["name"], parent, thread_id, int(msg_id))
            if context:
                text = f"{context}\n\n{text}" if text else context
        self._mark_delivered(thread_id or room_id, int(msg_id))
        logger.debug("Causerie: message %s from @%s in room %s (%s)", msg_id, username, room_id, chat_type)
        await self.handle_message(MessageEvent(
            text=text, message_type=msg_type, source=source, raw_message=msg, message_id=msg_id,
            media_urls=media_urls, media_types=media_types))

    def _gate(self, room_id: str, text: str, mentioned: bool) -> Optional[str]:
        """Dans un canal : ne garder que les messages adressés au bot ; retirer la mention du texte."""
        extra = self.config.extra or {}
        require = str(extra_or_secret(extra, "require_mention", "CAUSERIE_REQUIRE_MENTION", "true")).strip().lower() not in _TRUTHY_OFF
        free = _id_set(extra_or_secret(extra, "free_response_channels", "CAUSERIE_FREE_RESPONSE_CHANNELS", ""))
        if require and room_id not in free and not mentioned:
            return None
        if mentioned and self._bot_username:
            text = re.sub(rf"(?<![\w@])@{re.escape(self._bot_username)}(?![\w.-])", "", text, flags=re.IGNORECASE)
        return text

    def _mark_delivered(self, key: str, msg_id: int) -> None:
        self._delivered.pop(key, None)
        self._delivered[key] = msg_id
        while len(self._delivered) > POINTERS_MAX:
            self._delivered.pop(next(iter(self._delivered)))

    async def _history(self, room_id: str, room_name: str, parent: Optional[str], thread_id: Optional[str],
                       msg_id: int) -> str:
        """Messages récents que Hermes n'a pas encore vus, mis en forme pour précéder la demande.

        Hermes ne reçoit que les messages qui lui sont adressés : sans cela, il ignore ce qui s'est
        dit dans le canal. Dans un fil, on joint le fil ; sinon, les derniers messages du canal.
        Ce qui lui a déjà été transmis dans la même conversation n'est pas répété.
        """
        if not self._history_limit:
            return ""
        if parent:
            status, data = await self._api("GET", f"/messages/{parent}/thread")
            rows = ([data.get("root")] + list(data.get("replies") or [])) if status == 200 and isinstance(data, dict) else None
            where = f"the thread of #{room_name}"
        else:
            status, data = await self._api("GET", f"/rooms/{room_id}/messages?before={msg_id}&limit={self._history_limit}")
            rows = data.get("messages") if status == 200 and isinstance(data, dict) else None
            where = f"#{room_name}"
        if rows is None:
            logger.warning("Causerie: could not read recent messages of room %s (%s), request sent without context",
                           room_id, self._error_text(status, data))
            return ""
        already = self._delivered.get(thread_id or room_id)
        lines: List[str] = []
        for row in rows:
            if not isinstance(row, dict) or not isinstance(row.get("id"), int) or row["id"] >= msg_id:
                continue
            author = row.get("user") or {}
            if author.get("id") is None:
                continue  # message système
            if already is not None and (row["id"] <= already or author.get("id") == self._bot_id):
                continue  # déjà dans la conversation de Hermes
            body = (row.get("body") or "").strip()
            names = [a.get("name") for a in (row.get("attachments") or []) if isinstance(a, dict) and a.get("name")]
            if names:
                body = (body + " " if body else "") + "[files: " + ", ".join(names) + "]"
            if not body:
                continue
            if len(body) > HISTORY_BODY_MAX:
                body = body[:HISTORY_BODY_MAX].rstrip() + " […]"
            who = "you" if author.get("id") == self._bot_id else (author.get("displayName") or author.get("username") or "?")
            when = self._when(row.get("createdAt"))
            lines.append(f"[{when}] {who}: {body}" if when else f"{who}: {body}")
        lines = lines[-self._history_limit:]
        while len(lines) > 1 and sum(len(line) + 1 for line in lines) > HISTORY_TOTAL_MAX:
            lines.pop(0)
        if not lines:
            return ""
        logger.debug("Causerie: %d context message(s) attached from %s", len(lines), where)
        return (f"[Recent messages in {where}, oldest first. Context only: answer the request that follows.]\n"
                + "\n".join(lines) + "\n[End of recent messages]")

    @staticmethod
    def _when(created_at: Any) -> str:
        """Date lisible d'un message (Causerie donne des millisecondes depuis 1970)."""
        if isinstance(created_at, (int, float)) and created_at > 0:
            try:
                return datetime.fromtimestamp(created_at / 1000, tz=timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
            except (OverflowError, OSError, ValueError):
                return ""
        return str(created_at or "")[:16].replace("T", " ")

    def _remember_message(self, msg_id: str, parent: Optional[str]) -> None:
        self._seen[msg_id] = parent
        while len(self._seen) > SEEN_MAX:
            self._seen.pop(next(iter(self._seen)))

    async def _download_attachments(self, attachments: List[Dict[str, Any]]) -> Tuple[List[str], List[str]]:
        """Copie les fichiers joints dans le cache de Hermes (leurs liens expirent)."""
        if not attachments or not self._session:
            return [], []
        from gateway.platforms.base import (
            cache_audio_from_bytes_async, cache_document_from_bytes_async, cache_image_from_bytes_async)
        paths: List[str] = []
        mimes: List[str] = []
        for att in attachments[:MAX_ATTACHMENTS_IN]:
            name, mime, url = att.get("filename") or "fichier", att.get("mime") or "application/octet-stream", att.get("url") or ""
            if not url or (att.get("size") or 0) > MAX_DOWNLOAD_BYTES:
                logger.warning("Causerie: attachment %s skipped (missing link or over %d MB)", name, MAX_DOWNLOAD_BYTES // 1024 // 1024)
                continue
            full = url if url.startswith("http") else self._base_url + url
            if not full.startswith(self._base_url + "/"):
                logger.warning("Causerie: attachment %s skipped (link outside the Causerie server)", name)
                continue
            try:
                async with self._session.get(full, headers=self._headers()) as resp:
                    if resp.status >= 400:
                        logger.warning("Causerie: attachment %s not downloaded (HTTP %s)", name, resp.status)
                        continue
                    data = await resp.content.read(MAX_DOWNLOAD_BYTES + 1)
                if len(data) > MAX_DOWNLOAD_BYTES:
                    logger.warning("Causerie: attachment %s skipped (too large)", name)
                    continue
                if mime.startswith("image/"):
                    paths.append(await cache_image_from_bytes_async(data, Path(name).suffix or ".png"))
                elif mime.startswith("audio/"):
                    paths.append(await cache_audio_from_bytes_async(data, Path(name).suffix or ".ogg"))
                else:
                    paths.append(await cache_document_from_bytes_async(data, name))
                mimes.append(mime)
            except Exception as exc:
                logger.warning("Causerie: attachment %s not downloaded: %s", name, exc)
        return paths, mimes

    # --- Envoi ---

    async def _thread_root(self, reply_to: Optional[str], metadata: _Metadata) -> Optional[int]:
        """Message racine du fil où répondre, ou None pour écrire dans le salon."""
        # Seul le fil indiqué par Hermes ouvre un fil. « reply_to » désigne le message auquel on
        # répond : il ne compte que s'il est déjà dans un fil (sinon un message direct en ouvrirait un).
        thread_id = (metadata or {}).get("thread_id")
        candidate = thread_id or reply_to
        if not candidate:
            return None
        candidate = str(candidate)
        if not thread_id:
            parent = self._seen.get(candidate)
            return int(parent) if parent and parent.isdigit() else None
        if candidate not in self._seen:
            status, data = await self._api("GET", f"/messages/{candidate}")
            if status != 200 or not isinstance(data, dict) or not isinstance(data.get("message"), dict):
                logger.debug("Causerie: thread root %s not found, sending to the room", candidate)
                return None
            parent = data["message"].get("parentId")
            self._remember_message(candidate, str(parent) if parent else None)
        root = self._seen.get(candidate) or candidate
        return int(root) if root.isdigit() else None

    async def _post(self, chat_id: str, body: str, reply_to: Optional[str], metadata: _Metadata,
                    attachment_ids: Optional[List[int]] = None) -> SendResult:
        payload: Dict[str, Any] = {"body": body}
        root = await self._thread_root(reply_to, metadata)
        if root:
            payload["parentId"] = root
        if attachment_ids:
            payload["attachmentIds"] = attachment_ids
        status, data = await self._api("POST", f"/rooms/{chat_id}/messages", payload)
        if status == 404 and root:
            # Le message racine a disparu : la réponse part dans le salon plutôt que de se perdre.
            payload.pop("parentId", None)
            status, data = await self._api("POST", f"/rooms/{chat_id}/messages", payload)
        if status == 201 and isinstance(data, dict) and isinstance(data.get("message"), dict):
            message = data["message"]
            self._remember_message(str(message["id"]), str(message["parentId"]) if message.get("parentId") else None)
            return SendResult(success=True, message_id=str(message["id"]))
        return SendResult(success=False, error=self._error_text(status, data))

    async def send(self, chat_id: str, content: str, reply_to: Optional[str] = None,
                   metadata: _Metadata = None) -> SendResult:
        if not content:
            return SendResult(success=True)
        result = SendResult(success=True)
        for chunk in self.truncate_message(content, MAX_MESSAGE_LENGTH):
            result = await self._post(str(chat_id), chunk, reply_to, metadata)
            if not result.success:
                break
        return result

    async def edit_message(self, chat_id: str, message_id: str, content: str, *, finalize: bool = False) -> SendResult:
        status, data = await self._api("PATCH", f"/messages/{message_id}", {"body": content[:MAX_MESSAGE_LENGTH]})
        if status == 200:
            return SendResult(success=True, message_id=str(message_id))
        return SendResult(success=False, error=self._error_text(status, data))

    async def send_typing(self, chat_id: str, metadata: _Metadata = None) -> None:
        ws = self._ws
        if ws is None or ws.closed or not str(chat_id).isdigit():
            return
        event: Dict[str, Any] = {"type": "typing", "roomId": int(chat_id)}
        thread_id = (metadata or {}).get("thread_id")
        if thread_id and str(thread_id).isdigit():
            event["parentId"] = int(self._seen.get(str(thread_id)) or thread_id)
        try:
            await ws.send_json(event)
        except Exception as exc:
            logger.debug("Causerie: typing indicator not sent: %s", exc)

    async def get_chat_info(self, chat_id: str) -> Dict[str, Any]:
        room = await self._room(str(chat_id))
        return {"name": room["name"] or str(chat_id), "type": self._chat_type(room["type"])}

    # --- Fichiers ---

    async def _upload(self, file_path: str, file_name: Optional[str] = None) -> Tuple[Optional[int], str]:
        import aiohttp
        path = Path(file_path)
        if not path.is_file():
            return None, f"file not found: {path.name}"
        name = file_name or path.name
        form = aiohttp.FormData()
        try:
            data = await asyncio.to_thread(path.read_bytes)
        except OSError as exc:
            return None, f"cannot read {path.name}: {exc}"
        form.add_field("files", data, filename=name, content_type=mimetypes.guess_type(name)[0] or "application/octet-stream")
        try:
            async with self._session.post(f"{self._base_url}/api/uploads", data=form, headers=self._headers(),
                                          timeout=aiohttp.ClientTimeout(total=120)) as resp:
                body = await resp.json(content_type=None)
                if resp.status == 201 and body.get("attachments"):
                    return body["attachments"][0]["id"], ""
                logger.warning("Causerie: upload of %s refused: %s", name, self._error_text(resp.status, body))
                return None, self._error_text(resp.status, body)
        except (aiohttp.ClientError, asyncio.TimeoutError, ValueError) as exc:
            logger.warning("Causerie: upload of %s failed: %s", name, exc)
            return None, str(exc)

    async def _send_file(self, chat_id: str, file_path: str, caption: Optional[str], reply_to: Optional[str],
                         metadata: _Metadata, file_name: Optional[str] = None) -> SendResult:
        file_id, error = await self._upload(file_path, file_name)
        if file_id is None:
            return SendResult(success=False, error=f"File upload failed: {error}")
        return await self._post(str(chat_id), (caption or "")[:MAX_MESSAGE_LENGTH], reply_to, metadata, [file_id])

    async def send_image_file(self, chat_id: str, image_path: str, caption: Optional[str] = None,
                              reply_to: Optional[str] = None, metadata: _Metadata = None, **kwargs: Any) -> SendResult:
        return await self._send_file(chat_id, image_path, caption, reply_to, metadata)

    async def send_document(self, chat_id: str, file_path: str, caption: Optional[str] = None,
                            file_name: Optional[str] = None, reply_to: Optional[str] = None,
                            metadata: _Metadata = None, **kwargs: Any) -> SendResult:
        return await self._send_file(chat_id, file_path, caption, reply_to, metadata, file_name)

    async def send_voice(self, chat_id: str, audio_path: str, caption: Optional[str] = None,
                         reply_to: Optional[str] = None, metadata: _Metadata = None, **kwargs: Any) -> SendResult:
        return await self._send_file(chat_id, audio_path, caption, reply_to, metadata)

    async def send_video(self, chat_id: str, video_path: str, caption: Optional[str] = None,
                         reply_to: Optional[str] = None, metadata: _Metadata = None, **kwargs: Any) -> SendResult:
        return await self._send_file(chat_id, video_path, caption, reply_to, metadata)

    async def send_image(self, chat_id: str, image_url: str, caption: Optional[str] = None,
                         reply_to: Optional[str] = None, metadata: _Metadata = None) -> SendResult:
        # Causerie affiche l'aperçu d'une image dont l'adresse est dans le message.
        return await self.send(chat_id, f"{caption}\n{image_url}".strip() if caption else image_url, reply_to, metadata)


# --- Envoi hors passerelle (tâches planifiées quand la passerelle ne tourne pas) ---

async def _standalone_send(pconfig: Any, chat_id: str, message: str, *, thread_id: Optional[str] = None,
                           media_files: Optional[list] = None, force_document: bool = False) -> Dict[str, Any]:
    import aiohttp
    url, token = _url_and_token(pconfig)
    if not url or not token:
        return {"success": False, "error": "causerie standalone send: CAUSERIE_URL or CAUSERIE_TOKEN not configured"}
    if not chat_id:
        return {"success": False, "error": "causerie standalone send: no room given"}
    payload: Dict[str, Any] = {"body": (message or "")[:MAX_MESSAGE_LENGTH]}
    if thread_id and str(thread_id).isdigit():
        payload["parentId"] = int(thread_id)
    try:
        async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=30)) as session:
            async with session.post(f"{url}/api/rooms/{chat_id}/messages", json=payload,
                                    headers={"Authorization": f"Bearer {token}"}) as resp:
                body = await resp.json(content_type=None)
                if resp.status == 201:
                    return {"success": True, "platform": PLATFORM, "chat_id": str(chat_id),
                            "message_id": str(body["message"]["id"])}
                error = body.get("error") if isinstance(body, dict) else str(body)[:200]
                return {"success": False, "error": f"causerie HTTP {resp.status}: {error}"}
    except Exception as exc:
        return {"success": False, "error": f"causerie standalone send failed: {exc}"}


# --- Enregistrement du plugin ---

def _env_enablement() -> Optional[dict]:
    """Active le connecteur quand l'adresse et le jeton sont dans l'environnement."""
    if not (get_scoped_secret("CAUSERIE_URL", "") or "").strip() or not (get_scoped_secret("CAUSERIE_TOKEN", "") or "").strip():
        return None
    return seed_extra_from_env(
        (("CAUSERIE_URL", "url", lambda v: v.strip().rstrip("/")), ("CAUSERIE_TOKEN", "token", None),
         ("CAUSERIE_REQUIRE_MENTION", "require_mention", None),
         ("CAUSERIE_FREE_RESPONSE_CHANNELS", "free_response_channels", None),
         ("CAUSERIE_REPLY_MODE", "reply_mode", None),
         ("CAUSERIE_HISTORY_LIMIT", "history_limit", None)),
        home_env="CAUSERIE_HOME_CHANNEL")


def register(ctx: Any) -> None:
    """Point d'entrée appelé par le système de plugins de Hermes."""
    import dataclasses
    kwargs: Dict[str, Any] = dict(
        name=PLATFORM, label="Causerie", adapter_factory=CauserieAdapter,
        check_fn=check_requirements, validate_config=validate_config,
        required_env=["CAUSERIE_URL", "CAUSERIE_TOKEN"], install_hint="pip install aiohttp",
        allowed_users_env="CAUSERIE_ALLOWED_USERS", allow_all_env="CAUSERIE_ALLOW_ALL_USERS",
        max_message_length=MAX_MESSAGE_LENGTH, platform_hint=_PLATFORM_HINT, emoji="💬",
    )
    optional = (
        ("is_connected", is_connected),
        ("env_enablement_fn", _env_enablement),
        ("cron_deliver_env_var", "CAUSERIE_HOME_CHANNEL"),
        ("standalone_sender_fn", _standalone_send),
        ("dashboard_description", "Connect Hermes to Causerie channels and direct messages."),
        ("dashboard_env_vars", ("CAUSERIE_URL", "CAUSERIE_TOKEN", "CAUSERIE_ALLOWED_USERS")),
        ("allowlist_suppresses_pairing", True),
        ("display_tier", "medium"),
    )
    # Les anciennes versions de Hermes refusent les réglages qu'elles ne connaissent pas.
    try:
        from gateway.platform_registry import PlatformEntry
        known = {f.name for f in dataclasses.fields(PlatformEntry)}
    except Exception:
        known = set()
    kwargs.update({key: value for key, value in optional if key in known})
    ctx.register_platform(**kwargs)
