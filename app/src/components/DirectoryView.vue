<script setup>
/** Annuaire : toutes les personnes, les canaux publics et les équipes, avec une recherche. */
import { computed, onMounted, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, openRoom, joinRoom, openProfile, can } from '../store.js';
import Avatar from './Avatar.vue';
import Emoji from './Emoji.vue';
import Icon from './Icon.vue';

const emit = defineEmits(['menu']);
const tab = ref('people');
const q = ref('');
const rooms = ref([]);
const browsable = can('browse-directory') && state.me.role !== 'guest';
onMounted(() => {
  if (browsable) api.get('/rooms/browse').then((r) => (rooms.value = r.rooms)).catch(() => {});
});

/** Comparaison sans accents ni majuscules. */
const norm = (s) => (s ?? '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
const match = (...fields) => {
  const n = norm(q.value.trim());
  return !n || fields.some((f) => norm(f).includes(n));
};

const people = computed(() => Object.values(state.users)
  .filter((u) => !u.bot && !u.disabled && match(u.displayName, u.username, u.jobTitle, u.statusText))
  .sort((a, b) => Number(!!b.online) - Number(!!a.online) || a.displayName.localeCompare(b.displayName, 'fr')));
const channels = computed(() => rooms.value.filter((r) => !r.isTeam && match(r.name, r.topic, r.teamName)));
const teams = computed(() => rooms.value.filter((r) => r.isTeam && match(r.name, r.topic)));
const TABS = computed(() => [
  ['people', 'Personnes', people.value.length],
  ...(browsable ? [['channels', 'Canaux', channels.value.length], ['teams', 'Équipes', teams.value.length]] : []),
]);

async function open(r) {
  await attempt(() => (r.joined || state.rooms[r.id] ? openRoom(r.id) : joinRoom(r.id)));
}
</script>

<template>
  <main class="room directory">
    <header class="room-head">
      <button class="icon-btn mobile-only" aria-label="Menu" @click="emit('menu')"><Icon name="menu" /></button>
      <Icon name="book" :size="18" />
      <h2>Annuaire</h2>
    </header>
    <div class="directory-body">
      <div class="directory-tools">
        <input v-model="q" type="search" placeholder="Nom, fonction, canal…" aria-label="Rechercher dans l'annuaire" autofocus />
        <div class="segmented" role="tablist">
          <button v-for="[id, label, n] in TABS" :key="id" role="tab" :aria-selected="tab === id" :class="{ active: tab === id }" @click="tab = id">
            {{ label }} <span class="muted">{{ n }}</span>
          </button>
        </div>
      </div>

      <ul v-if="tab === 'people'" class="directory-list">
        <li v-for="u in people" :key="u.id">
          <button class="directory-item" @click="openProfile(u.id, $event)">
            <Avatar :user="u" :size="40" :online="!!u.online" />
            <span class="directory-main">
              <strong>{{ u.displayName }}</strong> <span class="muted small">@{{ u.username }}</span>
              <span v-if="u.role === 'guest'" class="guest-badge">invité</span>
              <span v-if="u.jobTitle" class="directory-sub">{{ u.jobTitle }}</span>
              <span v-if="u.statusText" class="directory-sub muted"><Emoji v-if="u.statusEmoji" :value="u.statusEmoji" /> {{ u.statusText }}</span>
            </span>
          </button>
        </li>
        <li v-if="!people.length" class="muted">Personne ne correspond.</li>
      </ul>

      <ul v-else class="directory-list">
        <li v-for="r in tab === 'teams' ? teams : channels" :key="r.id">
          <button class="directory-item" @click="open(r)">
            <span class="directory-icon"><Icon :name="r.isTeam ? 'team' : 'hash'" /></span>
            <span class="directory-main">
              <strong>{{ r.name }}</strong>
              <span v-if="r.teamName" class="muted small"> · {{ r.teamName }}</span>
              <span v-if="r.topic" class="directory-sub muted">{{ r.topic }}</span>
            </span>
            <span class="muted small nowrap">{{ r.memberCount }} membre{{ r.memberCount > 1 ? 's' : '' }}</span>
            <span class="btn small">{{ r.joined ? 'Ouvrir' : 'Rejoindre' }}</span>
          </button>
        </li>
        <li v-if="!(tab === 'teams' ? teams : channels).length" class="muted">Aucun résultat.</li>
      </ul>
    </div>
  </main>
</template>
