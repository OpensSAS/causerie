<script setup>
// Barre du haut : recherche, création, affichage de la liste et menu du compte.
// Sur téléphone (compact), elle se loge en tête du volet des conversations, sans le champ de recherche.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { state, openRoom, openDm, can, logout, setPanel, setStatus, setPrefs, attempt } from '../store.js';
import { roomIcon } from '../format.js';
import { t } from '../i18n.js';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';
import Emoji from './Emoji.vue';

const props = defineProps({ compact: Boolean });
const emit = defineEmits(['modal', 'navigate']);

const open = ref(null); // menu ouvert : 'user' | 'view' | 'create' | 'search'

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
  open.value = null;
  attempt(() => setStatus({ status: value }));
}

// Préférences d'affichage de la liste des conversations (suivies d'un appareil à l'autre).
const prefs = computed(() => state.me.prefs ?? {});
const view = computed(() => prefs.value.sidebarView || 'medium');
const showAvatars = computed(() => prefs.value.sidebarAvatars !== false);
const flag = (key, def) => prefs.value[key] ?? def;
const setPref = (p) => attempt(() => setPrefs(p));
const VIEWS = [['extended', t('Étendu'), 'listOrdered'], ['medium', t('Moyen'), 'listBullet'], ['condensed', t('Condensé'), 'menu']];
const SORTS = [['activity', t('Activité'), 'clock'], ['name', t('Nom'), 'sort']];
const GROUPS = [['groupUnread', t('Non lu'), 'unread', false], ['groupFavorites', t('Favoris'), 'star', true], ['groupTypes', t('Types'), 'layout', true]];

const toggle = (name) => (open.value = open.value === name ? null : name);
function modal(name) {
  open.value = null;
  emit('modal', name);
}
function panel(type) {
  open.value = null;
  setPanel({ type });
  emit('navigate');
}

// ---- Recherche : aller à une conversation, écrire à quelqu'un, ou chercher dans les messages ----
const query = ref('');
const field = ref(null);
const selected = ref(0);
const room = computed(() => state.rooms[state.currentRoomId]);
const roomLabel = (r) => (r.type === 'dm' ? r.name : `#${r.name}`);
const matches = (text, s) => (text ?? '').toLowerCase().includes(s);
const items = computed(() => {
  const s = query.value.trim().toLowerCase();
  if (!s) return [];
  const rooms = Object.values(state.rooms).filter((r) => matches(r.name, s))
    .sort((a, b) => b.lastMessageAt - a.lastMessageAt).slice(0, 6);
  // Personnes avec qui aucune conversation à deux n'est encore ouverte.
  const known = new Set(Object.values(state.rooms).map((r) => r.dmUser?.id).filter(Boolean));
  const people = Object.values(state.users)
    .filter((u) => u.id !== state.me.id && !u.disabled && !known.has(u.id) && (matches(u.displayName, s) || matches(u.username, s)))
    .slice(0, 4);
  return [
    ...rooms.map((r) => ({ kind: 'room', key: `r${r.id}`, room: r })),
    ...people.map((u) => ({ kind: 'user', key: `u${u.id}`, user: u })),
    ...(room.value ? [{ kind: 'search', key: 'here', roomId: room.value.id }] : []),
    { kind: 'search', key: 'all', roomId: null },
  ];
});
watch(query, () => {
  selected.value = 0;
  open.value = query.value.trim() ? 'search' : null;
});
function closeSearch() {
  query.value = '';
  open.value = null;
  field.value?.blur();
}
function pick(item) {
  const text = query.value.trim();
  closeSearch();
  if (item.kind === 'room') openRoom(item.room.id);
  else if (item.kind === 'user') attempt(() => openDm(item.user.id));
  // « nonce » : une nouvelle recherche remplace celle déjà affichée dans le volet.
  else setPanel({ type: 'search', roomId: item.roomId, query: text, nonce: Date.now() });
}
function onSearchKey(e) {
  if (e.key === 'Escape') return closeSearch();
  if (!items.value.length) return;
  if (e.key === 'ArrowDown') selected.value = (selected.value + 1) % items.value.length;
  else if (e.key === 'ArrowUp') selected.value = (selected.value - 1 + items.value.length) % items.value.length;
  else if (e.key === 'Enter') pick(items.value[selected.value]);
  else return;
  e.preventDefault();
}

// Les menus se ferment au clic ailleurs et avec Échap ; Ctrl+K mène à la recherche.
const closeMenus = () => (open.value = null);
function onKey(e) {
  if (e.key === 'Escape') closeMenus();
  else if (!props.compact && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    // Dans la zone de rédaction, Ctrl+K sur un texte sélectionné reste le raccourci du lien.
    if (e.target.closest?.('[contenteditable]') && !window.getSelection()?.isCollapsed) return;
    e.preventDefault();
    e.stopPropagation();
    field.value?.focus();
    field.value?.select();
  }
}
onMounted(() => {
  document.addEventListener('click', closeMenus);
  document.addEventListener('keydown', onKey, true);
});
onBeforeUnmount(() => {
  document.removeEventListener('click', closeMenus);
  document.removeEventListener('keydown', onKey, true);
});
</script>

<template>
  <header class="topbar" :class="{ compact }" @click.stop="closeMenus">
    <button class="me" :title="state.me.displayName" @click.stop="toggle('user')">
      <Avatar :user="state.me" :size="32" :online="state.connected" />
      <span class="me-name">
        <strong>{{ state.me.displayName }}</strong>
        <small :title="meLine">{{ meLine }}</small>
      </span>
    </button>

    <div class="topbar-tools">
      <button class="icon-btn" :class="{ on: open === 'view' }" :title="t('Affichage de la liste')" @click.stop="toggle('view')">
        <Icon name="sort" />
      </button>
      <button class="icon-btn" :class="{ on: open === 'create' }" :title="t('Créer')" @click.stop="toggle('create')">
        <Icon name="plus" />
      </button>
      <button class="icon-btn" :title="t('Mis de côté')" @click="panel('saved')">
        <Icon name="bookmark" />
      </button>
      <button v-if="compact" class="icon-btn" :title="t('Rechercher dans les messages')" @click="panel('search')">
        <Icon name="search" />
      </button>
    </div>

    <div v-if="!compact" class="topbar-search" role="search" @click.stop>
      <Icon name="search" :size="16" />
      <input ref="field" v-model="query" :placeholder="t('Rechercher (Ctrl+K)')" :aria-label="t('Rechercher')"
        role="combobox" aria-autocomplete="list" :aria-expanded="open === 'search'" aria-controls="topbar-results"
        @keydown="onSearchKey" @focus="query.trim() && (open = 'search')" />
      <div v-if="open === 'search'" id="topbar-results" class="popover search-menu" role="listbox">
        <button v-for="(item, i) in items" :key="item.key" role="option" :aria-selected="i === selected"
          :class="{ on: i === selected }" @mousemove="selected = i" @click="pick(item)">
          <template v-if="item.kind === 'room'">
            <Avatar v-if="item.room.dmUser" :user="state.users[item.room.dmUser.id] ?? item.room.dmUser" :size="20" />
            <Icon v-else :name="roomIcon(item.room)" :size="16" />
            <span class="grow">{{ item.room.name }}</span>
          </template>
          <template v-else-if="item.kind === 'user'">
            <Avatar :user="item.user" :size="20" />
            <span class="grow">{{ item.user.displayName }} <small class="muted">@{{ item.user.username }}</small></span>
          </template>
          <template v-else>
            <Icon name="search" :size="16" />
            <span class="grow">{{ item.roomId
              ? t('Rechercher « {texte} » dans {lieu}', { texte: query.trim(), lieu: roomLabel(room) })
              : t('Rechercher « {texte} » dans tous les messages', { texte: query.trim() }) }}</span>
          </template>
        </button>
      </div>
    </div>

    <div v-if="open === 'view'" class="popover view-menu" role="menu" @click.stop>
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
    <div v-if="open === 'create'" class="popover create-menu" role="menu" @click.stop>
      <button @click="modal('newDm')"><Icon name="users" /> {{ t('Message direct') }}</button>
      <template v-if="state.me.role !== 'guest'">
        <button v-if="can('create-channel') || can('create-private')" @click="modal('newRoom')"><Icon name="hash" /> {{ t('Canal') }}</button>
        <template v-if="can('browse-directory')">
          <hr />
          <button @click="modal('browse')"><Icon name="compass" /> {{ t('Parcourir les canaux') }}</button>
        </template>
      </template>
    </div>
    <div v-if="open === 'user'" class="popover user-menu" @click.stop>
      <button v-for="st in STATUSES" :key="st.value" @click="pickStatus(st.value)">
        <Icon :name="(state.me.status || 'auto') === st.value ? 'check' : 'blank'" /> {{ st.label }}
      </button>
      <hr />
      <button @click="modal('status')"><Emoji v-if="state.me.statusEmoji" :value="state.me.statusEmoji" /><Icon v-else name="smile" />
        {{ state.me.statusText ? state.me.statusText : t('Définir un statut') }}</button>
      <hr />
      <button @click="modal('profile')"><Icon name="settings" /> {{ t('Réglages') }}</button>
      <button v-if="state.me.role === 'admin'" @click="modal('admin')"><Icon name="shield" /> {{ t('Administration') }}</button>
      <button @click="logout()"><Icon name="logout" /> {{ t('Se déconnecter') }}</button>
    </div>
  </header>
</template>
