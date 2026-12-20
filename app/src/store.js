import { reactive } from 'vue';
import { api, connectRealtime, setToken, isApp, serverUrl } from './api.js';
import { loadBranding, applyBranding } from './branding.js';
import { showNotification, openExternal, takeShare } from './native.js';
import { setCustomEmojis } from './custom-emoji.js';
import { setMyTeams } from './markdown.js';
import { t } from './i18n.js';

/* ------------------------------------------------------------------ */
/* État partagé                                                         */
/* ------------------------------------------------------------------ */

const initial = () => ({
  me: null,
  drafts: {}, // "roomId:parentId" -> texte commencé (synchronisé avec le serveur)
  receipts: {}, // roomId -> { userId: seenId } (accusés de lecture des autres membres)
  booted: false,
  users: {},
  rooms: {},
  currentRoomId: null,
  messages: {}, // roomId -> { items, hasMore, hasNewer, loaded, loadingOlder, loadingNewer }
  threads: {}, // rootId -> { root, replies, following }
  saved: {}, // messageId -> true : messages mis de côté
  quoting: {}, // "roomId:parentId" -> message cité dans la zone de saisie
  followed: {}, // rootId -> { rootId, roomId, unread, mentions, lastReplyId, root } : fils suivis
  typing: {}, // "roomId:parentId" -> { userId: { name, at } }
  panel: null, // { type: 'thread', id } | { type: 'members' } | { type: 'search', roomId? }
  connected: false,
  divider: {}, // roomId -> lastReadId à l'ouverture (ligne « Nouveaux messages »)
  holdUnread: {}, // roomId -> true : ne pas marquer comme lu automatiquement
  highlightId: null,
  toast: null,
  // Résultat de la dernière « Resynchroniser maintenant » (Mon profil › Sécurité).
  ssoSync: null,
  commands: [], // commandes « / » proposées dans la zone de saisie
  teams: [], // équipes : { id, name, handle, description, memberCount, mine }
  scheduled: { scheduled: [], reminders: [] }, // mes messages programmés et rappels
  ephemeral: {}, // "roomId:parentId" -> réponses de commandes visibles de moi seul
  emojis: [], // emoji personnalisés { id, name, url }
  calls: { enabled: false, baseUrl: '' }, // appels Jitsi
  gifs: { provider: '', apiKey: '', filter: 'strict' }, // GIF : Giphy ou Klipy
  directory: false, // annuaire affiché à la place de la conversation
  profileCard: null, // { userId, x, y } : fiche profil ouverte
  modalRequest: null, // fenêtre demandée hors de la barre latérale (ex. depuis un message)
  modalData: null, // contexte de cette fenêtre
  share: null, // partage reçu d'une autre application, en attente d'une conversation : { text, files, skipped }
  shareFor: null, // le même, une fois la conversation choisie : { roomId, text, files }
});

export const state = reactive(initial());

function reset() {
  Object.assign(state, initial(), { booted: true });
}

let toastTimer;
export function toast(text, kind = 'error') {
  state.toast = { text, kind };
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (state.toast = null), 4000);
}

/** Exécute une action et affiche son erreur éventuelle. */
export async function attempt(fn) {
  try {
    return await fn();
  } catch (err) {
    toast(err.message || String(err));
    return undefined;
  }
}

/* ------------------------------------------------------------------ */
/* Outils                                                               */
/* ------------------------------------------------------------------ */

const byId = (list) => Object.fromEntries(list.map((x) => [x.id, x]));
const byRoot = (list) => Object.fromEntries(list.map((x) => [x.rootId, x]));

/** Fils suivis, les plus récemment actifs d'abord. */
export function followedThreads() {
  return Object.values(state.followed).sort((a, b) => b.lastReplyId - a.lastReplyId);
}

/** Ce qui demande l'attention (titre de la fenêtre, badge) : messages directs, mentions, fils suivis. */
export function unreadTotal() {
  let n = 0;
  for (const r of Object.values(state.rooms)) n += r.type === 'dm' && r.notify !== 'none' ? r.unread : r.mentions;
  for (const t of Object.values(state.followed)) n += t.unread;
  return n;
}

function upsertRoom(room) {
  state.rooms[room.id] = room;
}

function replaceMessage(message) {
  if (message.parentId == null) {
    const list = state.messages[message.roomId];
    if (list) {
      const i = list.items.findIndex((x) => x.id === message.id);
      if (i >= 0) list.items[i] = message;
    }
    if (state.threads[message.id]) state.threads[message.id].root = message;
  } else {
    const t = state.threads[message.parentId];
    if (t) {
      const i = t.replies.findIndex((x) => x.id === message.id);
      if (i >= 0) t.replies[i] = message;
    }
  }
}

function addMessage(message) {
  if (message.parentId == null) {
    const list = state.messages[message.roomId];
    if (!list || list.hasNewer || list.items.some((x) => x.id === message.id)) return;
    list.items.push(message);
  } else {
    const t = state.threads[message.parentId];
    if (!t || t.replies.some((x) => x.id === message.id)) return;
    t.replies.push(message);
  }
}

export function sortedRooms(rooms = state.rooms) {
  return Object.values(rooms).sort((a, b) => b.lastMessageAt - a.lastMessageAt);
}

/** Modérer : épingler, supprimer les messages des autres, retirer des membres, changer le sujet. */
export const canModerate = (room) =>
  state.me?.role === 'admin' || (room?.type !== 'dm' && (room?.role === 'owner' || room?.role === 'moderator'));
/** Gérer : renommer, supprimer, archiver, passer en annonces, nommer les modérateurs. */
export const canManage = (room) => state.me?.role === 'admin' || (room?.type !== 'dm' && room?.role === 'owner');
/** Raison pour laquelle on ne peut pas écrire ici (null si on peut). */
export function postBlockedReason(room, inThread = false) {
  if (!room) return null;
  if (room.archived) return t('Ce canal est archivé : il reste consultable, mais on ne peut plus y écrire.');
  if (room.readOnly && !inThread && !canModerate(room)) {
    return t("Canal d'annonces : seuls les modérateurs y publient. Vous pouvez répondre dans le fil d'une annonce.");
  }
  return null;
}

export async function setMemberRole(roomId, userId, role) {
  await api.post(`/rooms/${roomId}/members/${userId}/role`, { role });
}

/* ------------------------------------------------------------------ */
/* Session                                                              */
/* ------------------------------------------------------------------ */

let realtime = null;

function endSession() {
  realtime?.close();
  realtime = null;
  setToken(null);
  // Rien du compte précédent ne doit rester : brouillons en attente d'envoi, aperçus, emojis, dernier salon.
  for (const t of draftTimers.values()) clearTimeout(t);
  draftTimers.clear();
  previews.clear();
  setCustomEmojis([]);
  localStorage.removeItem('causerie.room');
  reset();
}

/** Résultat d'une synchronisation SSO, en une phrase. */
export function ssoSyncText(r) {
  if (!r || r.failed) return t("La synchronisation n'a pas abouti : le détail est dans le journal du serveur.");
  if (!r.found) {
    return t("Votre fournisseur d'identité ne transmet pas le champ « {champ} » : vos équipes n'ont pas changé. Un administrateur doit l'ajouter chez le fournisseur.", { champ: r.claim });
  }
  if (!r.received.length) return t("Votre fournisseur d'identité n'a transmis aucun groupe pour votre compte.");
  const groupes = r.received.join(', ');
  if (!r.teams.length) return t('Groupes reçus : {groupes}. Aucun ne correspond à une équipe de Causerie.', { groupes });
  return t('Groupes reçus : {groupes}. Équipes : {equipes}.', { groupes, equipes: r.teams.join(', ') });
}

/** Retour du fournisseur SSO : ?sso=<code> (à échanger) ou ?sso_error=<message>. */
export const ssoError = { value: '' };
async function finishSso() {
  const params = new URLSearchParams(location.search);
  const code = params.get('sso');
  ssoError.value = params.get('sso_error') ?? '';
  if (!code && !ssoError.value) return;
  params.delete('sso');
  params.delete('sso_error');
  history.replaceState(null, '', location.pathname + (params.size ? `?${params}` : ''));
  if (!code) return;
  try {
    const { token, ssoSync } = await api.post('/auth/sso/exchange', { code, client: isApp ? 'app' : undefined });
    if (token) setToken(token);
    if (sessionStorage.getItem('causerie.sso-resync')) {
      sessionStorage.removeItem('causerie.sso-resync');
      // Retour là d'où la synchronisation est partie, avec ce qu'elle a donné.
      state.ssoSync = ssoSync ?? { failed: true };
      state.modalRequest = 'settings:securite';
    }
    const next = sessionStorage.getItem('causerie.after-sso');
    sessionStorage.removeItem('causerie.after-sso');
    if (next?.startsWith('/') && !next.startsWith('//')) location.replace(next);
  } catch (err) {
    ssoError.value = err.message;
  }
}

/** Lien de confirmation d'adresse (?verify=…) : message affiché ensuite (connexion ou toast). */
export const emailNotice = { value: '', error: false };
async function finishEmailLink() {
  const params = new URLSearchParams(location.search);
  const token = params.get('verify');
  if (!token) return;
  params.delete('verify');
  history.replaceState(null, '', location.pathname + (params.size ? `?${params}` : ''));
  try {
    const r = await api.post('/auth/email/verify', { token });
    Object.assign(emailNotice, { value: t('Adresse {email} confirmée.', { email: r.email }), error: false });
  } catch (err) {
    Object.assign(emailNotice, { value: err.message, error: true });
  }
}

export async function boot() {
  api.onUnauthorized = endSession;
  if (!isApp || serverUrl()) await loadBranding();
  await finishSso();
  await finishEmailLink();
  // Lien « nouveau mot de passe » : on affiche l'écran de connexion, en mode réinitialisation.
  if (new URLSearchParams(location.search).has('reset')) {
    state.booted = true;
    return;
  }
  try {
    if (isApp && !localStorage.getItem('causerie.token')) throw new Error('pas de session');
    const { user } = await api.get('/me');
    await startSession(user);
  } catch {
    state.booted = true;
  }
}

export async function startSession(user) {
  const [{ users }, { rooms }, { threads }, { messages: savedList }, { drafts: draftList }] = await Promise.all([
    api.get('/users'), api.get('/rooms'), api.get('/threads'), api.get('/saved'), api.get('/drafts').catch(() => ({ drafts: [] })),
  ]);
  const saved = Number(localStorage.getItem('causerie.room'));
  const roomMap = byId(rooms);
  // Dernière conversation ouverte ; l'écran d'accueil si c'est là qu'on était.
  const atHome = localStorage.getItem('causerie.room') === 'accueil';
  const first = atHome ? null : roomMap[saved] ? saved : sortedRooms(roomMap).find((r) => r.type !== 'dm')?.id ?? null;
  user.prefs = withDevice(user.prefs);
  applyPrefs(user.prefs);
  Object.assign(state, {
    me: user, users: byId(users), rooms: roomMap, followed: byRoot(threads),
    saved: Object.fromEntries(savedList.map((m) => [m.id, true])), booted: true,
    drafts: Object.fromEntries(draftList.map((d) => [draftKey(d.roomId, d.parentId), d.body])),
  });
  realtime?.close();
  realtime = connectRealtime({ onEvent: handleEvent, onStatus: onConnection });
  loadCommands();
  loadTeams();
  loadScheduled();
  api.get('/emojis').then((r) => {
    state.emojis = r.emojis;
    setCustomEmojis(r.emojis);
  }).catch(() => {});
  api.get('/calls/config').then((r) => (state.calls = r)).catch(() => {});
  api.get('/gifs/config').then((r) => (state.gifs = r)).catch(() => {});
  if (emailNotice.value) {
    toast(emailNotice.value, emailNotice.error ? undefined : 'info');
    emailNotice.value = '';
  }
  // Lien vers un message (…/?m=123) : on l'ouvre au lieu du dernier salon.
  const linked = Number(new URLSearchParams(location.search).get('m'));
  if (linked) {
    history.replaceState(null, '', location.pathname);
    if (await attempt(() => openMessageById(linked))) return;
  }
  if (first) {
    await openRoom(first);
    // Réouverture automatique (démarrage) : un salon marqué « non lu » volontairement le reste.
    if (roomMap[first].markedUnread) state.holdUnread[first] = true;
  }
}

export async function logout() {
  await api.post('/auth/logout').catch(() => {});
  endSession();
}

async function onConnection(connected) {
  const was = state.connected;
  state.connected = connected;
  if (connected) {
    sentIdle = null;
    reportIdle();
  }
  // Après une coupure : on récupère les salons et les messages manqués.
  if (connected && !was && state.me) {
    try {
      const [{ rooms }, { users }, { threads }] = await Promise.all([api.get('/rooms'), api.get('/users'), api.get('/threads')]);
      state.rooms = byId(rooms);
      state.users = byId(users);
      state.followed = byRoot(threads);
      const roomId = state.currentRoomId;
      const cur = roomId && state.messages[roomId];
      if (cur?.loaded && !cur.hasNewer) {
        const lastId = cur.items.length ? cur.items[cur.items.length - 1].id : 0;
        const { messages } = await api.get(`/rooms/${roomId}/messages?after=${lastId}&limit=200`);
        for (const m of messages) addMessage(m);
        autoMarkRead();
      }
    } catch (err) {
      console.warn('Resynchronisation impossible', err);
    }
  }
}

/* ------------------------------------------------------------------ */
/* Événements temps réel                                                */
/* ------------------------------------------------------------------ */

function handleEvent(ev) {
  switch (ev.type) {
    case 'message.created':
      addMessage(ev.message);
      clearTyping(ev.message.roomId, ev.message.parentId, ev.message.user?.id);
      notify(ev.message, ev.mentionedUserIds);
      if (ev.message.roomId === state.currentRoomId && ev.message.parentId == null) autoMarkRead();
      break;
    case 'message.updated':
      replaceMessage(ev.message);
      break;
    case 'message.deleted':
      if (ev.parentId == null) {
        const list = state.messages[ev.roomId];
        if (list) list.items = list.items.filter((x) => x.id !== ev.messageId);
        if (state.panel?.type === 'thread' && state.panel.id === ev.messageId) state.panel = null;
        delete state.threads[ev.messageId];
        delete state.followed[ev.messageId];
      } else {
        const t = state.threads[ev.parentId];
        if (t) t.replies = t.replies.filter((x) => x.id !== ev.messageId);
      }
      break;
    case 'emojis.updated':
      state.emojis = ev.emojis;
      setCustomEmojis(ev.emojis);
      break;
    case 'gifs.updated':
      state.gifs = { provider: ev.provider, apiKey: ev.apiKey, filter: ev.filter };
      break;
    case 'calls.updated':
      state.calls = { enabled: ev.enabled, baseUrl: ev.baseUrl };
      break;
    case 'roles.updated':
      // Droits modifiés : on recharge les siens (boutons affichés ou non).
      api.get('/me').then(({ user }) => (state.me = { ...state.me, ...user, prefs: withDevice(user.prefs) })).catch(() => {});
      break;
    case 'branding.updated':
      applyBranding(ev.branding);
      state.homeVersion = (state.homeVersion ?? 0) + 1;
      break;
    case 'teams.changed':
      loadTeams();
      break;
    case 'prefs.updated':
      if (state.me) state.me.prefs = withDevice(ev.prefs);
      applyPrefs(withDevice(ev.prefs));
      break;
    case 'receipt':
      if (state.receipts[ev.roomId]) state.receipts[ev.roomId][ev.userId] = ev.seenId;
      break;
    case 'receipts.changed':
      if (state.receipts[ev.roomId]) loadReceipts(ev.roomId);
      break;
    case 'room.updated':
      upsertRoom(ev.room);
      if (ev.room.id === state.currentRoomId && (ev.room.unread > 0 || ev.room.mentions > 0)) autoMarkRead();
      break;
    case 'room.removed':
      delete state.rooms[ev.roomId];
      if (state.currentRoomId === ev.roomId) {
        state.currentRoomId = null;
        state.panel = null;
        const next = sortedRooms()[0];
        if (next) openRoom(next.id);
      }
      break;
    case 'draft.updated':
      if (ev.clientId !== CLIENT_ID) {
        const k = draftKey(ev.roomId, ev.parentId);
        if (ev.body) state.drafts[k] = ev.body;
        else delete state.drafts[k];
        window.dispatchEvent(new CustomEvent('causerie:draft-remote', { detail: k }));
      }
      break;
    case 'saved.changed':
      if (ev.saved) state.saved[ev.messageId] = true;
      else delete state.saved[ev.messageId];
      break;
    case 'thread.updated':
      state.followed[ev.thread.rootId] = ev.thread;
      if (state.threads[ev.thread.rootId]) state.threads[ev.thread.rootId].following = true;
      autoMarkThreadRead();
      break;
    case 'thread.removed':
      delete state.followed[ev.rootId];
      if (state.threads[ev.rootId]) state.threads[ev.rootId].following = false;
      break;
    case 'presence':
      for (const u of [state.users[ev.userId], state.me?.id === ev.userId ? state.me : null]) {
        if (u) Object.assign(u, { online: ev.online, presence: ev.presence });
      }
      break;
    case 'user.updated':
      state.users[ev.user.id] = ev.user;
      if (state.me?.id === ev.user.id) Object.assign(state.me, ev.user);
      break;
    case 'me.updated':
      api.get('/me').then(({ user }) => Object.assign(state.me, user)).catch(() => {});
      break;
    case 'commands.changed':
      loadCommands();
      break;
    case 'scheduled.changed':
      loadScheduled();
      break;
    case 'server.restored':
      // Données remplacées par une sauvegarde : on repart de zéro.
      location.reload();
      break;
    case 'typing': {
      const key = `${ev.roomId}:${ev.parentId ?? ''}`;
      state.typing[key] = { ...(state.typing[key] || {}), [ev.userId]: { name: ev.displayName, at: Date.now() } };
      break;
    }
    default:
  }
}

function clearTyping(roomId, parentId, userId) {
  const who = state.typing[`${roomId}:${parentId ?? ''}`];
  if (who?.[userId]) delete who[userId];
}

// Les indicateurs « en train d'écrire » expirent après 6 s.
setInterval(() => {
  const now = Date.now();
  for (const who of Object.values(state.typing)) {
    for (const [id, v] of Object.entries(who)) if (now - v.at >= 6000) delete who[id];
  }
}, 2000);

/* Inactivité : après 10 minutes sans activité, on apparaît « absent » (statut automatique). */
const IDLE_AFTER = 10 * 60 * 1000;
let lastActivity = Date.now();
let sentIdle = null;
function reportIdle() {
  const idle = Date.now() - lastActivity >= IDLE_AFTER;
  if (idle === sentIdle || !realtime || !state.connected) return;
  sentIdle = idle;
  realtime.send({ type: 'idle', idle });
}
function onActivity() {
  const wasIdle = sentIdle === true;
  lastActivity = Date.now();
  if (wasIdle) reportIdle();
}
for (const ev of ['pointerdown', 'keydown', 'wheel', 'focus']) window.addEventListener(ev, onActivity, { passive: true });
window.addEventListener('pointermove', () => {
  if (Date.now() - lastActivity > 30000) onActivity();
}, { passive: true });
setInterval(reportIdle, 30000);

/** Statut choisi : auto | away | busy, et message libre. */
/* Brouillons synchronisés ------------------------------------------ */

// Identifie cette fenêtre : elle ignore l'écho de ses propres brouillons.
const CLIENT_ID = Math.random().toString(36).slice(2);
export const draftKey = (roomId, parentId) => `${roomId}:${parentId ?? ''}`;
const draftTimers = new Map();

/** Garde le brouillon localement tout de suite et l'envoie au serveur après une courte pause. */
export function setDraft(roomId, parentId, body) {
  const k = draftKey(roomId, parentId);
  if (body.trim()) state.drafts[k] = body;
  else delete state.drafts[k];
  clearTimeout(draftTimers.get(k));
  draftTimers.set(k, setTimeout(() => {
    draftTimers.delete(k);
    api.put('/drafts', { roomId, parentId: parentId ?? null, body, clientId: CLIENT_ID }).catch(() => {});
  }, 700));
}

/** Après envoi : le serveur efface déjà le brouillon ; on annule l'envoi en attente. */
export function dropDraft(roomId, parentId) {
  const k = draftKey(roomId, parentId);
  clearTimeout(draftTimers.get(k));
  draftTimers.delete(k);
  delete state.drafts[k];
}

/* Préférences : thème, taille du texte, accusés de lecture ---------- */

const PREFS_KEY = 'causerie.prefs';
const darkQuery = window.matchMedia?.('(prefers-color-scheme: dark)');

/** Applique les préférences à la page (et les garde pour le prochain démarrage, avant connexion). */
export function applyPrefs(prefs) {
  const p = prefs ?? JSON.parse(localStorage.getItem(PREFS_KEY) || '{}');
  if (prefs) localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
  const theme = p.theme === 'dark' || (p.theme !== 'light' && darkQuery?.matches) ? 'dark' : 'light';
  document.documentElement.dataset.theme = theme;
  document.documentElement.dataset.textSize = p.textSize || 'normal';
}
// « Comme le système » suit le changement de thème de Windows/macOS en direct.
darkQuery?.addEventListener?.('change', () => applyPrefs(state.me?.prefs));

/**
 * Réglages d'affichage : propres à chaque appareil (un téléphone et un ordinateur n'ont pas les mêmes
 * besoins), donc gardés ici et jamais envoyés au serveur. Les autres préférences suivent le compte.
 */
const DEVICE_KEY = 'causerie.device';
const DEVICE_PREFS = ['theme', 'textSize', 'sidebarView', 'sidebarAvatars', 'sidebarSort', 'groupUnread', 'groupFavorites', 'groupTypes'];

function devicePrefs() {
  try {
    return JSON.parse(localStorage.getItem(DEVICE_KEY) || '{}') ?? {};
  } catch {
    return {};
  }
}

/** Préférences du compte, avec par-dessus les réglages d'affichage de cet appareil. */
function withDevice(prefs) {
  return { ...(prefs ?? {}), ...devicePrefs() };
}

export async function setPrefs(patch) {
  const local = {};
  const account = {};
  for (const [key, value] of Object.entries(patch)) (DEVICE_PREFS.includes(key) ? local : account)[key] = value;
  if (Object.keys(local).length) localStorage.setItem(DEVICE_KEY, JSON.stringify({ ...devicePrefs(), ...local }));
  if (Object.keys(account).length) {
    const { user } = await api.patch('/me', { prefs: account });
    Object.assign(state.me, user);
  }
  state.me.prefs = withDevice(state.me.prefs);
  applyPrefs(state.me.prefs);
}

export async function loadReceipts(roomId) {
  try {
    const { receipts } = await api.get(`/rooms/${roomId}/receipts`);
    state.receipts[roomId] = Object.fromEntries(receipts.map((r) => [r.userId, r.seenId]));
  } catch {
    // Sans accusés, rien à afficher.
  }
}

export async function setStatus(data) {
  const { user } = await api.patch('/me', data);
  Object.assign(state.me, user);
}

export async function uploadAvatar(blob) {
  const fd = new FormData();
  fd.append('avatar', blob, 'avatar.webp');
  const { user } = await api.post('/me/avatar', fd);
  Object.assign(state.me, user);
}

export async function removeAvatar() {
  const { user } = await api.del('/me/avatar');
  Object.assign(state.me, user);
}

let lastTypingSent = 0;
export function sendTyping(roomId, parentId = null) {
  if (Date.now() - lastTypingSent < 3000) return;
  lastTypingSent = Date.now();
  realtime?.send({ type: 'typing', roomId, parentId });
}

/* ------------------------------------------------------------------ */
/* Notifications                                                        */
/* ------------------------------------------------------------------ */

function notify(message, mentionedUserIds = []) {
  const me = state.me;
  if (!me || message.user?.id === me.id) return;
  const room = state.rooms[message.roomId];
  if (!room) return;
  const isDm = room.type === 'dm';
  const mentioned = mentionedUserIds.includes(me.id);
  // Fil : on n'est prévenu que si on le suit (ou qu'on y est mentionné).
  const followsThread = message.parentId != null && !!state.followed[message.parentId];
  const mode = room.notify === 'default' || !room.notify ? (isDm ? 'all' : 'mentions') : room.notify;
  if (mode === 'none') return;
  if (mode === 'mentions' && !mentioned && !(followsThread && !isDm)) return;
  if (mode === 'all' && message.parentId != null && !followsThread && !mentioned) return;
  if (document.visibilityState === 'visible' && document.hasFocus() && state.currentRoomId === message.roomId) return;
  const nom = message.user?.displayName ?? t('Message');
  const salon = room.name;
  const inThread = message.parentId != null;
  let title;
  if (!isDm) title = inThread ? t('{nom} · fil dans #{salon}', { nom, salon }) : t('{nom} dans #{salon}', { nom, salon });
  else if ((room.dmUsers?.length ?? 0) > 1) title = inThread ? t('{nom} · fil ({salon})', { nom, salon }) : `${nom} (${salon})`;
  else title = inThread ? t('{nom} · fil', { nom }) : nom;
  const body = message.body || (message.attachments.length ? t('📎 Fichier joint') : '');
  showNotification({
    title,
    body: body.slice(0, 200),
    tag: `room-${room.id}`,
    onClick: () => (message.parentId != null ? openFollowedThread({ roomId: room.id, rootId: message.parentId }) : openRoom(room.id)),
  });
}

/* ------------------------------------------------------------------ */
/* Salons et messages                                                   */
/* ------------------------------------------------------------------ */

export async function openRoom(roomId) {
  const room = state.rooms[roomId];
  if (!room) return;
  localStorage.setItem('causerie.room', String(roomId));
  state.directory = false;
  const keepPanel = state.currentRoomId === roomId ? state.panel : state.panel?.type === 'search' ? state.panel : null;
  state.currentRoomId = roomId;
  state.panel = keepPanel;
  state.divider[roomId] = room.unread > 0 || room.markedUnread ? room.lastReadId : null;
  state.holdUnread[roomId] = false;
  state.highlightId = null;
  await loadLatest(roomId);
  autoMarkRead();
  loadReceipts(roomId);
}

/** Écran d'accueil : aucune conversation ouverte. */
export function openHome() {
  localStorage.setItem('causerie.room', 'accueil');
  state.directory = false;
  state.currentRoomId = null;
  state.panel = null;
}

/** Annuaire (personnes, canaux, équipes) à la place de la conversation. */
export function openDirectory() {
  state.directory = true;
  state.currentRoomId = null;
  state.panel = null;
}

/** Fiche profil d'une personne, ouverte près de l'élément cliqué. */
export function openProfile(userId, event) {
  const r = event?.currentTarget?.getBoundingClientRect?.();
  // Élément large (ligne de l'annuaire) : près du pointeur ; petit (avatar, nom) : juste à sa droite.
  const x = !r ? 200 : r.width > 160 && event.clientX ? event.clientX + 12 : r.right + 8;
  state.profileCard = { userId, x, y: r ? r.top : 120 };
}

/* Appels audio et vidéo (Jitsi) : la salle s'ouvre dans un nouvel onglet ou le navigateur du système. */
function callWindow() {
  // Ouvert tout de suite (clic) : sinon le navigateur bloquerait la fenêtre ouverte après la requête.
  const win = isApp ? null : window.open('', '_blank');
  // La page de visio (un autre site) ne doit pas pouvoir agir sur l'onglet de Causerie.
  if (win) win.opener = null;
  return win;
}
async function goToCall(url, win) {
  if (win) win.location.href = url;
  else await openExternal(url);
}
export async function startCall(roomId, kind = 'video') {
  const win = callWindow();
  try {
    const { url } = await api.post(`/rooms/${roomId}/call`, { kind });
    await goToCall(url, win);
  } catch (err) {
    win?.close();
    throw err;
  }
}
export async function joinCall(messageId) {
  const win = callWindow();
  try {
    const { url } = await api.post(`/messages/${messageId}/call/join`);
    await goToCall(url, win);
  } catch (err) {
    win?.close();
    throw err;
  }
}

/** Droit du compte connecté (rôle) ; les administrateurs ont tout. */
export function can(permission) {
  return state.me?.role === 'admin' || !!state.me?.permissions?.includes(permission);
}

export async function loadLatest(roomId) {
  const { messages, hasMore } = await api.get(`/rooms/${roomId}/messages?limit=50`);
  state.messages[roomId] = { items: messages, hasMore, hasNewer: false, loaded: true };
}

export async function loadOlder(roomId) {
  const cur = state.messages[roomId];
  if (!cur?.hasMore || cur.loadingOlder) return;
  cur.loadingOlder = true;
  try {
    const before = cur.items[0]?.id;
    const { messages, hasMore } = await api.get(`/rooms/${roomId}/messages?limit=50${before ? `&before=${before}` : ''}`);
    cur.items = [...messages, ...cur.items];
    cur.hasMore = hasMore;
  } catch (err) {
    toast(err.message);
  } finally {
    cur.loadingOlder = false;
  }
}

export async function loadNewer(roomId) {
  const cur = state.messages[roomId];
  if (!cur?.hasNewer || cur.loadingNewer) return;
  cur.loadingNewer = true;
  try {
    const after = cur.items[cur.items.length - 1]?.id ?? 0;
    const { messages, hasNewer } = await api.get(`/rooms/${roomId}/messages?limit=50&after=${after}`);
    cur.items = [...cur.items, ...messages];
    cur.hasNewer = hasNewer;
  } catch (err) {
    toast(err.message);
  } finally {
    cur.loadingNewer = false;
  }
}

/** Ouvre un salon positionné sur un message (résultat de recherche). */
export async function jumpToMessage(message) {
  const roomId = message.roomId;
  const targetId = message.parentId ?? message.id;
  if (state.currentRoomId !== roomId) await openRoom(roomId);
  const { messages, hasMore, hasNewer } = await api.get(`/rooms/${roomId}/messages?around=${targetId}`);
  state.messages[roomId] = { items: messages, hasMore, hasNewer, loaded: true };
  state.highlightId = targetId;
  if (message.parentId) openThread(message.parentId);
}

let readTimer = null;
export function autoMarkRead() {
  clearTimeout(readTimer);
  readTimer = setTimeout(() => {
    const roomId = state.currentRoomId;
    const room = state.rooms[roomId];
    if (!room || state.holdUnread[roomId]) return;
    if (document.visibilityState !== 'visible' || !document.hasFocus()) return;
    if (room.unread === 0 && !room.markedUnread && room.mentions === 0) return;
    api.post(`/rooms/${roomId}/read`).then(({ room: r }) => upsertRoom(r)).catch(() => {});
  }, 400);
}

let threadReadTimer;
/** Fil ouvert à l'écran : ses réponses sont lues. */
export function autoMarkThreadRead() {
  clearTimeout(threadReadTimer);
  threadReadTimer = setTimeout(() => {
    if (state.panel?.type !== 'thread') return;
    const t = state.followed[state.panel.id];
    if (!t || t.unread === 0) return;
    if (document.visibilityState !== 'visible' || !document.hasFocus()) return;
    api.post(`/threads/${t.rootId}/read`).catch(() => {});
  }, 400);
}

const onAttention = () => {
  autoMarkRead();
  autoMarkThreadRead();
};
window.addEventListener('focus', onAttention);
document.addEventListener('visibilitychange', onAttention);

// Partage reçu d'une autre application (Android) : l'application nous prévient quand il est
// prêt ; on regarde aussi au démarrage et à chaque retour au premier plan.
let checkingShare = false;
export async function checkShare() {
  if (checkingShare) return;
  checkingShare = true;
  try {
    const share = await takeShare();
    if (!share) return;
    if (!share.text && !share.files.length) {
      toast(t("Le contenu partagé n'a pas pu être lu"));
      return;
    }
    state.share = share;
    state.shareFor = null;
    requestModal('share');
  } finally {
    checkingShare = false;
  }
}
window.addEventListener('causerie:partage', checkShare);
document.addEventListener('visibilitychange', () => document.visibilityState === 'visible' && checkShare());
checkShare();

export async function markUnreadFrom(message) {
  const roomId = message.roomId;
  const { room } = await api.post(`/rooms/${roomId}/unread`, { fromMessageId: message.id });
  upsertRoom(room);
  state.holdUnread[roomId] = true;
  state.divider[roomId] = room.lastReadId;
  toast(t('Marqué comme non lu à partir de ce message'), 'info');
}

export async function markRoomUnread(roomId) {
  const { room } = await api.post(`/rooms/${roomId}/unread`, {});
  upsertRoom(room);
  state.holdUnread[roomId] = true;
}

export async function setRoomNotify(roomId, notify) {
  const { room } = await api.post(`/rooms/${roomId}/notify`, { notify });
  upsertRoom(room);
}

export async function setFavorite(roomId, favorite) {
  const { room } = await api.post(`/rooms/${roomId}/favorite`, { favorite });
  upsertRoom(room);
}

export async function markRoomRead(roomId) {
  const { room } = await api.post(`/rooms/${roomId}/read`);
  upsertRoom(room);
  state.holdUnread[roomId] = false;
  state.divider[roomId] = null;
}

export async function sendMessage(roomId, { body, parentId = null, attachmentIds = [], quotedId = null, keepDraft = false }) {
  const { message } = await api.post(`/rooms/${roomId}/messages`, { body, parentId, attachmentIds, quotedId, keepDraft });
  // Si l'on consultait un ancien passage, on revient au présent.
  if (!parentId && state.messages[roomId]?.hasNewer) await loadLatest(roomId);
  addMessage(message);
  if (!parentId) {
    state.holdUnread[roomId] = false;
    state.divider[roomId] = null;
  }
  return message;
}

/* Citer, lien, épingler, mettre de côté ----------------------------- */

/** Prépare une citation dans la zone de saisie du salon (ou du fil ouvert). */
export function quoteMessage(message, inThread) {
  const parent = inThread ? message.parentId ?? message.id : null;
  state.quoting[`${message.roomId}:${parent ?? ''}`] = message;
  window.dispatchEvent(new CustomEvent('causerie:focus-composer', { detail: `${message.roomId}:${parent ?? ''}` }));
}

/** Adresse partageable d'un message : …/?m=123 (sur le serveur, pas dans l'application). */
export function messageLink(message) {
  const base = isApp ? serverUrl() : location.origin;
  return `${base}/?m=${message.id}`;
}

/** Reconnaît un lien vers un message de ce serveur. */
export function linkedMessageId(href) {
  try {
    const url = new URL(href, location.href);
    const base = new URL(isApp ? serverUrl() || location.origin : location.origin);
    if (url.origin !== base.origin || (url.pathname !== '/' && url.pathname !== '')) return null;
    return Number(url.searchParams.get('m')) || null;
  } catch {
    return null;
  }
}

/* Aperçus de liens (gardés en mémoire pour la session) */
const previews = new Map();
export function fetchPreview(url) {
  if (!previews.has(url)) {
    // Mémoire bornée : au-delà de 500 adresses, la plus ancienne est oubliée.
    if (previews.size >= 500) previews.delete(previews.keys().next().value);
    const pending = api
      .get(`/previews?${new URLSearchParams({ url })}`)
      .then((r) => r.preview)
      .catch(() => {
        // Un échec passager n'est pas retenu : l'aperçu sera redemandé plus tard.
        if (previews.get(url) === pending) previews.delete(url);
        return null;
      });
    previews.set(url, pending);
  }
  return previews.get(url);
}

/** Première adresse web d'un message, hors blocs de code et hors liens vers des messages. */
export function firstLink(body) {
  const text = (body ?? '').replace(/```[\s\S]*?```/g, ' ').replace(/`[^`\n]*`/g, ' ');
  for (const m of text.matchAll(/\bhttps?:\/\/[^\s<>"]+/g)) {
    const url = m[0].replace(/[.,;:!?)\]]+$/, '');
    if (!linkedMessageId(url)) return url;
  }
  return null;
}

export async function openMessageById(id) {
  const { message } = await api.get(`/messages/${id}`);
  await jumpToMessage(message);
  return true;
}

export async function setPinned(message, pin) {
  const { message: m } = pin ? await api.post(`/messages/${message.id}/pin`) : await api.del(`/messages/${message.id}/pin`);
  replaceMessage(m);
}

export async function setSaved(message, save) {
  if (save) await api.post(`/messages/${message.id}/save`);
  else await api.del(`/messages/${message.id}/save`);
  if (save) state.saved[message.id] = true;
  else delete state.saved[message.id];
}

export async function editMessage(id, body) {
  const { message } = await api.patch(`/messages/${id}`, { body });
  replaceMessage(message);
}

export async function deleteMessage(id) {
  await api.del(`/messages/${id}`);
}

export async function toggleReaction(id, emoji) {
  const { message } = await api.post(`/messages/${id}/reactions`, { emoji });
  replaceMessage(message);
}

export async function uploadFiles(files) {
  const fd = new FormData();
  for (const f of files) fd.append('files', f, f.name);
  const { attachments } = await api.post('/uploads', fd);
  return attachments;
}

export async function openThread(rootId) {
  state.panel = { type: 'thread', id: rootId };
  const { root, replies, following } = await api.get(`/messages/${rootId}/thread`);
  state.threads[rootId] = { root, replies, following };
  autoMarkThreadRead();
}

/** Ouvre un fil suivi depuis la liste : son salon, puis le fil. */
export async function openFollowedThread(t) {
  if (state.currentRoomId !== t.roomId) await openRoom(t.roomId);
  await openThread(t.rootId);
}

export async function setFollowing(rootId, follow) {
  if (follow) await api.post(`/threads/${rootId}/follow`);
  else await api.del(`/threads/${rootId}/follow`);
}

export function setPanel(panel) {
  state.panel = panel;
}

/** Ouvre une fenêtre (modale) depuis n'importe quel composant, avec son contexte. */
export function requestModal(name, data = null) {
  state.modalData = data;
  state.modalRequest = name;
}

/** Fenêtre de création d'une discussion, depuis le salon ouvert ou un de ses messages. */
export function startDiscussion(message = null) {
  requestModal('discussion', { roomId: message?.roomId ?? state.currentRoomId, message });
}

export async function createDiscussion(roomId, data) {
  const { room } = await api.post(`/rooms/${roomId}/discussions`, data);
  upsertRoom(room);
  openRoom(room.id);
  return room;
}

export async function createRoom(data) {
  const { room } = await api.post('/rooms', data);
  upsertRoom(room);
  openRoom(room.id);
  return room;
}

/** Message direct avec une personne (identifiant) ou plusieurs (liste d'identifiants). */
export async function openDm(who) {
  const { room } = await api.post('/rooms/dm', Array.isArray(who) ? { userIds: who } : { userId: who });
  upsertRoom(room);
  await openRoom(room.id);
  return room;
}

export async function joinRoom(roomId) {
  const { room } = await api.post(`/rooms/${roomId}/join`);
  upsertRoom(room);
  openRoom(room.id);
}

export async function leaveRoom(roomId) {
  await api.post(`/rooms/${roomId}/leave`);
}

export async function updateRoom(roomId, data) {
  const { room } = await api.patch(`/rooms/${roomId}`, data);
  upsertRoom(room);
}

export async function deleteRoom(roomId) {
  await api.del(`/rooms/${roomId}`);
}

/* Commandes « / », messages programmés, rappels, sondages ------------ */

/** Équipes : pour l'annuaire, les invitations dans un canal et les mentions. */
export function loadTeams() {
  return api.get('/teams').then((r) => {
    state.teams = r.teams;
    setMyTeams(r.teams.filter((t) => t.mine).map((t) => t.handle));
  }).catch(() => {});
}

export function loadCommands() {
  return api.get('/commands').then((r) => (state.commands = r.commands)).catch(() => {});
}

export function loadScheduled() {
  return api.get('/scheduled').then((r) => (state.scheduled = r)).catch(() => {});
}

/** « /meteo Paris » : réponse publiée dans le canal, ou visible de moi seul. */
export async function runCommand(roomId, parentId, text) {
  const r = await api.post('/commands/run', { roomId, parentId, text });
  if (r.message) addMessage(r.message);
  if (r.ephemeral) {
    const k = draftKey(roomId, parentId);
    state.ephemeral[k] = [...(state.ephemeral[k] ?? []), { ...r.ephemeral, id: Math.random(), at: Date.now() }].slice(-5);
  }
  return r;
}

/** Commande connue en tête du texte ? (sinon « /chemin/vers » reste un message normal). */
export function commandIn(text) {
  const m = text.trim().match(/^\/([a-z0-9][a-z0-9_-]*)(\s|$)/i);
  return m && state.commands.some((c) => c.name === m[1].toLowerCase()) ? m[1].toLowerCase() : null;
}

export async function scheduleMessage(roomId, parentId, body, sendAt, attachmentIds = []) {
  await api.post('/scheduled', { roomId, parentId, body, sendAt, attachmentIds });
  await loadScheduled();
}

export async function setReminder(messageId, remindAt) {
  await api.put(`/messages/${messageId}/reminder`, { remindAt });
  await loadScheduled();
}

export async function createPoll(roomId, parentId, poll) {
  const { message } = await api.post(`/rooms/${roomId}/polls`, { ...poll, parentId });
  addMessage(message);
  return message;
}

export async function votePoll(messageId, optionIds) {
  const r = await api.post(`/messages/${messageId}/vote`, { optionIds });
  replaceMessage(r.message);
  return r.myVotes;
}

export async function closePoll(messageId, closed) {
  const { message } = await api.post(`/messages/${messageId}/poll`, { closed });
  replaceMessage(message);
}
