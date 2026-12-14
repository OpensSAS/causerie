<script setup>
/** Annuaire : toutes les personnes, les canaux publics et les équipes (membres et canaux), avec une recherche. */
import { computed, onMounted, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, openRoom, joinRoom, openProfile, can } from '../store.js';
import { t } from '../i18n.js';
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
const channels = computed(() => rooms.value.filter((r) => match(r.name, r.topic)));
const teams = computed(() => state.teams.filter((t) => match(t.name, t.handle, t.description)));
const TABS = computed(() => [
  ['people', t('Personnes'), people.value.length],
  ...(browsable ? [['channels', t('Canaux'), channels.value.length]] : []),
  ...(state.teams.length ? [['teams', t('Équipes'), teams.value.length]] : []),
]);

// Équipe dépliée : ses membres et ses canaux.
const openTeam = ref(null);
const teamData = ref(null);
async function toggleTeam(t) {
  if (openTeam.value === t.id) return (openTeam.value = null);
  openTeam.value = t.id;
  teamData.value = null;
  const data = await api.get(`/teams/${t.id}`).catch(() => null);
  if (openTeam.value === t.id) teamData.value = data;
}

async function open(r) {
  await attempt(() => (r.joined || state.rooms[r.id] ? openRoom(r.id) : joinRoom(r.id)));
}
</script>

<template>
  <main class="room directory">
    <header class="room-head">
      <button class="icon-btn mobile-only" :aria-label="t('Menu')" @click="emit('menu')"><Icon name="menu" /></button>
      <Icon name="book" :size="18" />
      <h2>{{ t('Annuaire') }}</h2>
    </header>
    <div class="directory-body">
      <div class="directory-tools">
        <input v-model="q" type="search" :placeholder="t('Nom, fonction, canal…')" :aria-label="t(`Rechercher dans l'annuaire`)" autofocus />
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
              <span v-if="u.role === 'guest'" class="guest-badge">{{ t('invité') }}</span>
              <span v-if="u.jobTitle" class="directory-sub">{{ u.jobTitle }}</span>
              <span v-if="u.statusText" class="directory-sub muted"><Emoji v-if="u.statusEmoji" :value="u.statusEmoji" /> {{ u.statusText }}</span>
            </span>
          </button>
        </li>
        <li v-if="!people.length" class="muted">{{ t('Personne ne correspond.') }}</li>
      </ul>

      <ul v-else-if="tab === 'teams'" class="directory-list">
        <li v-for="team in teams" :key="team.id">
          <button class="directory-item" :aria-expanded="openTeam === team.id" @click="toggleTeam(team)">
            <span class="directory-icon"><Icon name="team" /></span>
            <span class="directory-main">
              <strong>{{ team.name }}</strong> <span class="muted small">@{{ team.handle }}</span>
              <span v-if="team.mine" class="room-badge">{{ t('Vous en faites partie') }}</span>
              <span v-if="team.description" class="directory-sub muted">{{ team.description }}</span>
            </span>
            <span class="muted small nowrap">{{ t('{n} membre | {n} membres', team.memberCount) }}</span>
            <Icon :name="openTeam === team.id ? 'chevronUp' : 'chevronDown'" :size="16" />
          </button>
          <div v-if="openTeam === team.id" class="team-detail">
            <p v-if="!teamData" class="muted small">{{ t('Chargement…') }}</p>
            <template v-else>
              <h4>{{ t('Membres') }}</h4>
              <p v-if="!teamData.members.length" class="muted small">{{ t("Personne dans cette équipe pour l'instant.") }}</p>
              <div class="team-people">
                <button v-for="u in teamData.members" :key="u.id" class="team-person" @click="openProfile(u.id, $event)">
                  <Avatar :user="state.users[u.id] ?? u" :size="24" /> {{ (state.users[u.id] ?? u).displayName }}
                </button>
              </div>
              <h4>{{ t('Canaux') }}</h4>
              <p v-if="!teamData.rooms.length" class="muted small">{{ t("Cette équipe n'est invitée dans aucun canal que vous pouvez voir.") }}</p>
              <ul class="team-rooms">
                <li v-for="r in teamData.rooms" :key="r.id">
                  <Icon :name="r.type === 'private' ? 'lock' : 'hash'" :size="16" />
                  <span class="team-room-text">
                    <strong>{{ r.name }}</strong>
                    <small>{{ r.autoJoin ? t('Rejoint d’office par l’équipe') : t('Proposé à l’équipe') }}<template v-if="r.topic"> · {{ r.topic }}</template></small>
                  </span>
                  <button v-if="r.canJoin" class="btn small" @click="open(r)">{{ r.joined ? t('Ouvrir') : t('Rejoindre') }}</button>
                </li>
              </ul>
            </template>
          </div>
        </li>
        <li v-if="!teams.length" class="muted">{{ t('Aucun résultat.') }}</li>
      </ul>

      <ul v-else class="directory-list">
        <li v-for="r in channels" :key="r.id">
          <button class="directory-item" @click="open(r)">
            <span class="directory-icon"><Icon name="hash" /></span>
            <span class="directory-main">
              <strong>{{ r.name }}</strong>
              <span v-if="r.topic" class="directory-sub muted">{{ r.topic }}</span>
            </span>
            <span class="muted small nowrap">{{ t('{n} membre | {n} membres', r.memberCount) }}</span>
            <span class="btn small">{{ r.joined ? t('Ouvrir') : t('Rejoindre') }}</span>
          </button>
        </li>
        <li v-if="!channels.length" class="muted">{{ t('Aucun résultat.') }}</li>
      </ul>
    </div>
  </main>
</template>
