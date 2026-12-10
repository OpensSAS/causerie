<script setup>
import { computed, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, openDm, attempt, toast, canModerate, canManage, setMemberRole } from '../store.js';
import PanelHead from './PanelHead.vue';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';

const room = computed(() => state.rooms[state.currentRoomId]);
const members = ref(null);
const adding = ref('');

function load() {
  if (!room.value) return;
  api.get(`/rooms/${room.value.id}/members`).then((r) => (members.value = r.members)).catch((e) => toast(e.message));
}
watch(() => [room.value?.id, room.value?.memberCount], load, { immediate: true });

const moderate = computed(() => canModerate(room.value));
const manage = computed(() => canManage(room.value));
const ROLE_LABELS = { owner: 'propriétaire', moderator: 'modérateur' };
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

async function kick(m) {
  const u = state.users[m.id] ?? m;
  if (!confirm(`Retirer ${u.displayName} du canal ?`)) return;
  await attempt(() => api.del(`/rooms/${room.value.id}/members/${m.id}`));
  load();
}
</script>

<template>
  <template v-if="room">
    <PanelHead :title="`Membres (${members?.length ?? room.memberCount})`" />
    <div class="panel-body">
      <form v-if="room.type !== 'dm' && state.me.role !== 'guest'" class="add-member" @submit.prevent="add">
        <select v-model="adding">
          <option value="">Ajouter un membre…</option>
          <option v-for="u in candidates" :key="u.id" :value="u.id">{{ u.displayName }} (@{{ u.username }})</option>
        </select>
        <button class="btn small" :disabled="!adding">Ajouter</button>
      </form>
      <ul class="member-list">
        <li v-for="m in members ?? []" :key="m.id">
          <Avatar :user="state.users[m.id] ?? m" :size="30" :online="!!(state.users[m.id] ?? m).online" />
          <span class="member-name">
            <strong>{{ (state.users[m.id] ?? m).displayName }} <span v-if="m.role === 'guest'" class="guest-badge">invité</span></strong>
            <small>@{{ m.username }}{{ ROLE_LABELS[m.memberRole] ? ` · ${ROLE_LABELS[m.memberRole]}` : '' }}{{ m.role === 'admin' ? ' · admin' : '' }}</small>
          </span>
          <button v-if="m.id !== state.me.id" class="icon-btn small" title="Message direct" @click="attempt(() => openDm(m.id))">
            <Icon name="thread" :size="16" />
          </button>
          <select v-if="manage && room.type !== 'dm'" class="role-select" :value="m.memberRole" title="Rôle dans le canal"
            @change="changeRole(m, $event.target.value)">
            <option value="member">Membre</option>
            <option value="moderator">Modérateur</option>
            <option value="owner">Propriétaire</option>
          </select>
          <button v-if="canKick(m)" class="icon-btn small danger" title="Retirer du canal" @click="kick(m)">
            <Icon name="x" :size="16" />
          </button>
        </li>
      </ul>
    </div>
  </template>
</template>
