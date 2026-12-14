<script setup>
import { computed, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, openDm, attempt, toast, canModerate, canManage, setMemberRole } from '../store.js';
import { t } from '../i18n.js';
import PanelHead from './PanelHead.vue';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';

const room = computed(() => state.rooms[state.currentRoomId]);
const members = ref(null);
const adding = ref('');
// Équipes invitées dans ce canal : leurs membres y entrent et en sortent avec elles.
const teams = ref([]);
const addingTeam = ref('');
const takesTeams = computed(() => room.value && room.value.type !== 'dm' && !room.value.parentId);

function load() {
  if (!room.value) return;
  api.get(`/rooms/${room.value.id}/members`).then((r) => (members.value = r.members)).catch((e) => toast(e.message));
  if (takesTeams.value) api.get(`/rooms/${room.value.id}/teams`).then((r) => (teams.value = r.teams)).catch(() => (teams.value = []));
  else teams.value = [];
}
watch(() => [room.value?.id, room.value?.memberCount], load, { immediate: true });

const moderate = computed(() => canModerate(room.value));
const manage = computed(() => canManage(room.value));
const ROLE_LABELS = { owner: t('propriétaire'), moderator: t('modérateur') };
// Un modérateur ne retire que les simples membres.
const canKick = (m) => m.id !== state.me.id && (manage.value || (moderate.value && m.memberRole === 'member'));

async function changeRole(m, role) {
  await attempt(() => setMemberRole(room.value.id, m.id, role));
  load();
}
const candidates = computed(() => {
  const ids = new Set((members.value ?? []).map((m) => m.id));
  return Object.values(state.users).filter((u) => !ids.has(u.id));
});

async function add() {
  if (!adding.value) return;
  await attempt(() => api.post(`/rooms/${room.value.id}/members`, { userId: Number(adding.value) }));
  adding.value = '';
  load();
}

const invitable = computed(() => state.teams.filter((t) => !teams.value.some((x) => x.id === t.id)));

async function inviteTeam() {
  if (!addingTeam.value) return;
  await attempt(() => api.post(`/rooms/${room.value.id}/teams`, { teamId: Number(addingTeam.value) }));
  addingTeam.value = '';
  load();
}

async function removeTeam(team) {
  if (!confirm(t("Retirer l'équipe « {nom} » du canal ? Les personnes qu'elle seule avait fait entrer en sortiront.", { nom: team.name }))) return;
  await attempt(() => api.del(`/rooms/${room.value.id}/teams/${team.id}`));
  load();
}

async function kick(m) {
  const u = state.users[m.id] ?? m;
  if (!confirm(t('Retirer {nom} du canal ?', { nom: u.displayName }))) return;
  await attempt(() => api.del(`/rooms/${room.value.id}/members/${m.id}`));
  load();
}
</script>

<template>
  <template v-if="room">
    <PanelHead :title="t('Membres ({n})', { n: members?.length ?? room.memberCount })" />
    <div class="panel-body">
      <form v-if="room.type !== 'dm' && state.me.role !== 'guest'" class="add-member" @submit.prevent="add">
        <select v-model="adding">
          <option value="">{{ t('Ajouter un membre…') }}</option>
          <option v-for="u in candidates" :key="u.id" :value="u.id">{{ u.displayName }} (@{{ u.username }})</option>
        </select>
        <button class="btn small" :disabled="!adding">{{ t('Ajouter') }}</button>
      </form>
      <section v-if="takesTeams && (teams.length || (moderate && invitable.length))" class="room-teams">
        <h4>{{ t('Équipes invitées') }}</h4>
        <ul v-if="teams.length">
          <li v-for="team in teams" :key="team.id">
            <Icon name="team" :size="18" />
            <span class="member-name">
              <strong>{{ team.name }}</strong>
              <small>@{{ team.handle }} · {{ t('{n} membre | {n} membres', team.memberCount) }}</small>
            </span>
            <button v-if="moderate" class="icon-btn small danger" :title="t(`Retirer l'équipe du canal`)" @click="removeTeam(team)">
              <Icon name="x" :size="16" />
            </button>
          </li>
        </ul>
        <form v-if="moderate && invitable.length" class="add-member" @submit.prevent="inviteTeam">
          <select v-model="addingTeam" :aria-label="t('Équipe à inviter')">
            <option value="">{{ t('Inviter une équipe…') }}</option>
            <option v-for="team in invitable" :key="team.id" :value="team.id">{{ team.name }} ({{ team.memberCount }})</option>
          </select>
          <button class="btn small" :disabled="!addingTeam">{{ t('Inviter') }}</button>
        </form>
      </section>
      <ul class="member-list">
        <li v-for="m in members ?? []" :key="m.id">
          <Avatar :user="state.users[m.id] ?? m" :size="30" :online="!!(state.users[m.id] ?? m).online" />
          <span class="member-name">
            <strong>{{ (state.users[m.id] ?? m).displayName }} <span v-if="m.role === 'guest'" class="guest-badge">{{ t('invité') }}</span></strong>
            <small>@{{ m.username }}{{ ROLE_LABELS[m.memberRole] ? ` · ${ROLE_LABELS[m.memberRole]}` : '' }}{{ m.role === 'admin' ? ` · ${t('admin')}` : '' }}</small>
          </span>
          <button v-if="m.id !== state.me.id" class="icon-btn small" :title="t('Message direct')" @click="attempt(() => openDm(m.id))">
            <Icon name="thread" :size="16" />
          </button>
          <select v-if="manage && room.type !== 'dm'" class="role-select" :value="m.memberRole" :title="t('Rôle dans le canal')"
            @change="changeRole(m, $event.target.value)">
            <option value="member">{{ t('Membre') }}</option>
            <option value="moderator">{{ t('Modérateur') }}</option>
            <option value="owner">{{ t('Propriétaire') }}</option>
          </select>
          <button v-if="canKick(m)" class="icon-btn small danger" :title="t('Retirer du canal')" @click="kick(m)">
            <Icon name="x" :size="16" />
          </button>
        </li>
      </ul>
    </div>
  </template>
</template>
