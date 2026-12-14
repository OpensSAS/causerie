<script setup>
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { state, openRoom, openHome, openDirectory, can, followedThreads, logout, setPanel, markRoomUnread, markRoomRead, setRoomNotify, setStatus, setFavorite, setPrefs, attempt } from '../store.js';
import { formatShort, roomIcon } from '../format.js';
import { t } from '../i18n.js';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';
import Emoji from './Emoji.vue';

const emit = defineEmits(['modal', 'navigate']);
const filter = ref('');
const menu = ref(null); // { roomId, x, y }
const userMenu = ref(false);
const viewMenu = ref(false);
const createMenu = ref(false);

const STATUS_LABEL = { online: t('En ligne'), away: t('Absent'), busy: t('Occupé'), offline: t('Hors ligne') };
const STATUSES = [
  { value: 'auto', label: t('Automatique') },
  { value: 'busy', label: t('Occupé') },
  { value: 'away', label: t('Absent') },
];
const meLine = computed(() => {
  if (!state.connected) return t('Reconnexion…');
  return state.me.statusText || STATUS_LABEL[state.me.presence] || t('En ligne');
});
function pickStatus(value) {
  userMenu.value = false;
  attempt(() => setStatus({ status: value }));
}
const muted = (r) => r.notify === 'none';
const isUnread = (r) => r.mentions > 0 || r.markedUnread || (r.unread > 0 && !muted(r));
const NOTIFY = [
  { value: 'default', label: t('Par défaut'), hint: (r) => (r.type === 'dm' ? t('tous les messages') : t('mentions seulement')) },
  { value: 'all', label: t('Tous les messages') },
  { value: 'mentions', label: t('Mentions seulement') },
  { value: 'none', label: t('Sourdine') },
];
// Préférences d'affichage de la barre latérale (suivies d'un appareil à l'autre).
const prefs = computed(() => state.me.prefs ?? {});
const view = computed(() => prefs.value.sidebarView || 'medium');
const showAvatars = computed(() => prefs.value.sidebarAvatars !== false);
const flag = (key, def) => prefs.value[key] ?? def;
const setPref = (p) => attempt(() => setPrefs(p));
const VIEWS = [['extended', t('Étendu'), 'listOrdered'], ['medium', t('Moyen'), 'listBullet'], ['condensed', t('Condensé'), 'menu']];
const SORTS = [['activity', t('Activité'), 'clock'], ['name', t('Nom'), 'sort']];
const GROUPS = [['groupUnread', t('Non lu'), 'unread', false], ['groupFavorites', t('Favoris'), 'star', true], ['groupTypes', t('Types'), 'layout', true]];

const list = computed(() => {
  const f = filter.value.toLowerCase();
  const rooms = Object.values(state.rooms).filter((r) => !f || r.name?.toLowerCase().includes(f));
  return prefs.value.sidebarSort === 'name'
    ? rooms.sort((a, b) => (a.name ?? '').localeCompare(b.name ?? '', 'fr', { sensitivity: 'base' }))
    : rooms.sort((a, b) => b.lastMessageAt - a.lastMessageAt);
});

/** Sections affichées, selon les regroupements choisis : non lus, favoris, puis par type. */
const sections = computed(() => {
  let rest = list.value;
  const out = [];
  const take = (pred) => {
    const picked = rest.filter(pred);
    rest = rest.filter((r) => !pred(r));
    return picked;
  };
  if (flag('groupUnread', false)) out.push({ key: 'unread', title: t('Non lus'), rooms: take(isUnread) });
  if (flag('groupFavorites', true)) out.push({ key: 'fav', title: t('Favoris'), rooms: take((r) => r.favorite) });
  if (flag('groupTypes', true)) {
    out.push({ key: 'discussions', title: t('Discussions'), rooms: take((r) => r.parentId) });
    out.push({ key: 'channels', title: t('Canaux'), rooms: take((r) => r.type !== 'dm'), actions: 'channels' });
    out.push({ key: 'dms', title: t('Messages directs'), rooms: take((r) => r.type === 'dm'), actions: 'dms' });
  } else {
    out.push({ key: 'all', title: t('Conversations'), rooms: rest });
  }
  // Les sections vides disparaissent, sauf celles qui portent les boutons de création.
  return out.filter((sec) => sec.rooms.length || sec.actions);
});

/** « Auteur : texte » du dernier message (présentation étendue). */
function preview(r) {
  const m = r.lastMessage;
  if (!m) return r.topic || '';
  const text = (m.body || (m.hasFiles ? t('Fichier joint') : '')).replace(/[*_`~>#]/g, '').replace(/\s+/g, ' ');
  // Conversation à deux : l'auteur est évident, sauf si c'est soi.
  if (r.dmUser && m.author === r.dmUser.displayName) return text;
  return t('{auteur} : {texte}', { auteur: m.author === state.me.displayName ? t('Vous') : m.author ?? t('Système'), texte: text });
}
const avatarSize = computed(() => ({ extended: 34, medium: 24, condensed: 18 })[view.value]);
const roomAvatar = (r) => ({ id: r.id, displayName: r.name ?? '?' });
const threadStats = computed(() => followedThreads().reduce(
  (acc, t) => ({ unread: acc.unread + t.unread, mentions: acc.mentions + t.mentions, count: acc.count + 1 }),
  { unread: 0, mentions: 0, count: 0 },
));
const menuRoom = computed(() => menu.value && state.rooms[menu.value.roomId]);
const peer = (r) => (r.dmUser ? state.users[r.dmUser.id] ?? r.dmUser : null);

function go(id) {
  openRoom(id);
  emit('navigate');
}

/** Ouvre un menu (en fermant les autres) ; un second clic le referme. */
function toggleMenu(name) {
  const which = { user: userMenu, view: viewMenu, create: createMenu }[name];
  const open = which.value;
  closeMenus();
  which.value = !open;
}

function closeMenus() {
  menu.value = null;
  userMenu.value = false;
  viewMenu.value = false;
  createMenu.value = false;
}

// Les menus se ferment au clic ailleurs dans la fenêtre et avec Échap.
const onKey = (e) => e.key === 'Escape' && closeMenus();
onMounted(() => {
  document.addEventListener('click', closeMenus);
  document.addEventListener('keydown', onKey);
});
onBeforeUnmount(() => {
  document.removeEventListener('click', closeMenus);
  document.removeEventListener('keydown', onKey);
});

function create(name) {
  createMenu.value = false;
  emit('modal', name);
}

function menuAction(fn) {
  const id = menu.value.roomId;
  menu.value = null;
  attempt(() => fn(id));
}

function openModal(name) {
  userMenu.value = false;
  emit('modal', name);
}
</script>

<template>
  <aside class="sidebar" @click="closeMenus">
    <header class="sidebar-head">
      <button class="me" @click.stop="toggleMenu('user')">
        <Avatar :user="state.me" :size="32" :online="state.connected" />
        <span class="me-name">
          <strong>{{ state.me.displayName }}</strong>
          <small :title="meLine">{{ meLine }}</small>
        </span>
      </button>
      <button class="icon-btn" :class="{ on: viewMenu }" :title="t('Affichage de la liste')" @click.stop="toggleMenu('view')">
        <Icon name="sort" />
      </button>
      <button class="icon-btn" :class="{ on: createMenu }" :title="t('Créer')" @click.stop="toggleMenu('create')">
        <Icon name="plus" />
      </button>
      <button class="icon-btn" :title="t('Mis de côté')" @click="setPanel({ type: 'saved' }); emit('navigate')">
        <Icon name="bookmark" />
      </button>
      <button class="icon-btn" :title="t('Rechercher dans les messages')" @click="setPanel({ type: 'search' }); emit('navigate')">
        <Icon name="search" />
      </button>
      <div v-if="viewMenu" class="popover view-menu" role="menu" @click.stop>
        <div class="menu-label">{{ t('Afficher') }}</div>
        <button v-for="v in VIEWS" :key="v[0]" role="menuitemradio" :aria-checked="view === v[0]" @click="setPref({ sidebarView: v[0] })">
          <Icon :name="v[2]" /> <span>{{ v[1] }}</span> <span class="radio" :class="{ on: view === v[0] }" />
        </button>
        <button role="menuitemcheckbox" :aria-checked="showAvatars" @click="setPref({ sidebarAvatars: !showAvatars })">
          <Icon name="user" /> <span>{{ t('Avatars') }}</span> <span class="switch" :class="{ on: showAvatars }" />
        </button>
        <hr />
        <div class="menu-label">{{ t('Trier par') }}</div>
        <button v-for="o in SORTS" :key="o[0]" role="menuitemradio" :aria-checked="flag('sidebarSort', 'activity') === o[0]"
          @click="setPref({ sidebarSort: o[0] })">
          <Icon :name="o[2]" /> <span>{{ o[1] }}</span> <span class="radio" :class="{ on: flag('sidebarSort', 'activity') === o[0] }" />
        </button>
        <hr />
        <div class="menu-label">{{ t('Regrouper par') }}</div>
        <button v-for="o in GROUPS" :key="o[0]" role="menuitemcheckbox" :aria-checked="flag(o[0], o[3])" @click="setPref({ [o[0]]: !flag(o[0], o[3]) })">
          <Icon :name="o[2]" /> <span>{{ o[1] }}</span> <span class="check-box" :class="{ on: flag(o[0], o[3]) }" />
        </button>
      </div>
      <div v-if="createMenu" class="popover create-menu" role="menu" @click.stop>
        <button @click="create('newDm')"><Icon name="users" /> {{ t('Message direct') }}</button>
        <template v-if="state.me.role !== 'guest'">
          <button v-if="can('create-channel') || can('create-private')" @click="create('newRoom')"><Icon name="hash" /> {{ t('Canal') }}</button>
          <template v-if="can('browse-directory')">
            <hr />
            <button @click="create('browse')"><Icon name="compass" /> {{ t('Parcourir les canaux') }}</button>
          </template>
        </template>
      </div>
      <div v-if="userMenu" class="popover user-menu" @click.stop>
        <button v-for="st in STATUSES" :key="st.value" @click="pickStatus(st.value)">
          <Icon :name="(state.me.status || 'auto') === st.value ? 'check' : 'blank'" /> {{ st.label }}
        </button>
        <hr />
        <button @click="openModal('status')"><Emoji v-if="state.me.statusEmoji" :value="state.me.statusEmoji" /><Icon v-else name="smile" />
          {{ state.me.statusText ? state.me.statusText : t('Définir un statut') }}</button>
        <hr />
        <button @click="openModal('profile')"><Icon name="settings" /> {{ t('Réglages') }}</button>
        <button v-if="state.me.role === 'admin'" @click="openModal('admin')"><Icon name="shield" /> {{ t('Administration') }}</button>
        <button @click="logout()"><Icon name="logout" /> {{ t('Se déconnecter') }}</button>
      </div>
    </header>

    <div class="sidebar-filter">
      <input v-model="filter" :placeholder="t('Filtrer les conversations')" />
    </div>

    <nav class="sidebar-scroll">
      <button class="room-item threads-entry" :class="{ active: state.currentRoomId === null && !state.directory }" @click="openHome(); emit('navigate')">
        <Icon name="home" :size="16" />
        <span class="room-name">{{ t('Accueil') }}</span>
      </button>
      <button class="room-item threads-entry" :class="{ active: state.directory }" @click="openDirectory(); emit('navigate')">
        <Icon name="book" :size="16" />
        <span class="room-name">{{ t('Annuaire') }}</span>
      </button>
      <button v-if="threadStats.count" class="room-item threads-entry"
        :class="{ active: state.panel?.type === 'threads', unread: threadStats.unread > 0 }"
        @click="setPanel({ type: 'threads' }); emit('navigate')">
        <Icon name="thread" :size="16" />
        <span class="room-name">{{ t('Fils suivis') }}</span>
        <span v-if="threadStats.mentions > 0" class="badge mention">@{{ threadStats.mentions }}</span>
        <span v-else-if="threadStats.unread > 0" class="badge">{{ threadStats.unread > 99 ? '99+' : threadStats.unread }}</span>
      </button>
      <button v-if="state.scheduled.scheduled.length || state.scheduled.reminders.length" class="room-item threads-entry"
        :class="{ active: state.panel?.type === 'scheduled', unread: state.scheduled.scheduled.some((s) => s.error) }"
        @click="setPanel({ type: 'scheduled' }); emit('navigate')">
        <Icon name="clock" :size="16" />
        <span class="room-name">{{ t('Programmés et rappels') }}</span>
        <span class="badge" :class="{ mention: state.scheduled.scheduled.some((s) => s.error) }">
          {{ state.scheduled.scheduled.length + state.scheduled.reminders.length }}</span>
      </button>
      <section v-for="sec in sections" :key="sec.key">
        <div class="section-head">
          <span>{{ sec.title }}</span>
          <template v-if="sec.actions === 'channels' && state.me.role !== 'guest'">
            <button class="icon-btn small" :title="t('Parcourir les canaux')" @click="emit('modal', 'browse')"><Icon name="compass" :size="16" /></button>
            <button class="icon-btn small" :title="t('Créer un canal')" @click="emit('modal', 'newRoom')"><Icon name="plus" :size="16" /></button>
          </template>
          <button v-else-if="sec.actions === 'dms'" class="icon-btn small" :title="t('Nouveau message direct')" @click="emit('modal', 'newDm')"><Icon name="plus" :size="16" /></button>
        </div>
        <ul>
          <li v-for="r in sec.rooms" :key="r.id">
            <button class="room-item" :class="[`view-${view}`, { active: r.id === state.currentRoomId, unread: isUnread(r), muted: muted(r), archived: r.archived }]"
              @click="go(r.id)" @contextmenu.prevent.stop="closeMenus(); menu = { roomId: r.id, x: $event.clientX, y: $event.clientY }">
              <template v-if="showAvatars">
                <Avatar v-if="peer(r)" :user="peer(r)" :size="avatarSize" :online="!!peer(r).online" />
                <Avatar v-else :user="roomAvatar(r)" :size="avatarSize" />
              </template>
              <Icon v-else :name="roomIcon(r)" :size="16" />
              <span class="room-text">
                <span class="room-name"><Icon v-if="showAvatars && r.type === 'private'" name="lock" :size="12" class="room-type" />{{ r.name }}</span>
                <span v-if="view === 'extended'" class="room-preview">{{ preview(r) }}</span>
              </span>
              <span class="room-side">
                <time v-if="view === 'extended' && r.lastMessage" class="room-time">{{ formatShort(r.lastMessageAt) }}</time>
                <span class="room-badges">
                  <Icon v-if="state.drafts[`${r.id}:`] && r.id !== state.currentRoomId" name="edit" :size="13" class="draft-icon" :title="t('Brouillon en cours')" />
                  <span v-if="r.mentions > 0" class="badge mention">@{{ r.mentions }}</span>
                  <Icon v-else-if="muted(r)" name="bellOff" :size="14" class="muted-icon" />
                  <span v-else-if="r.unread > 0" class="badge">{{ r.unread > 99 ? '99+' : r.unread }}</span>
                  <span v-else-if="r.markedUnread" class="dot" />
                </span>
              </span>
            </button>
          </li>
        </ul>
      </section>
    </nav>

    <div v-if="menuRoom" class="popover context-menu" :style="{ left: `${menu.x}px`, top: `${menu.y}px` }" @click.stop>
      <button @click="menuAction((id) => setFavorite(id, !menuRoom.favorite))">
        <Icon name="star" /> {{ menuRoom.favorite ? t('Retirer des favoris') : t('Ajouter aux favoris') }}
      </button>
      <button v-if="isUnread(menuRoom)" @click="menuAction(markRoomRead)"><Icon name="check" /> {{ t('Marquer comme lu') }}</button>
      <button v-else @click="menuAction(markRoomUnread)"><Icon name="unread" /> {{ t('Marquer comme non lu') }}</button>
      <div class="menu-label">{{ t('Notifications') }}</div>
      <button v-for="n in NOTIFY" :key="n.value" @click="menuAction((id) => setRoomNotify(id, n.value))">
        <Icon :name="(menuRoom.notify || 'default') === n.value ? 'check' : 'blank'" />
        {{ n.label }}<small v-if="n.hint" class="muted">&nbsp;({{ n.hint(menuRoom) }})</small>
      </button>
    </div>
  </aside>
</template>
