<script setup>
/** Canaux de l'équipe ouverte : rejoindre, ouvrir ; pour ses propriétaires, créer, rattacher, « automatique ». */
import { computed, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, openRoom, joinRoom, attempt } from '../store.js';
import PanelHead from './PanelHead.vue';
import Icon from './Icon.vue';

const emit = defineEmits(['modal']);
const data = ref(null);
const adding = ref(false);
const pick = ref('');
const teamId = computed(() => state.currentRoomId);

async function load() {
  const id = teamId.value;
  const r = await api.get(`/teams/${id}/rooms`).catch(() => null);
  if (id === teamId.value) data.value = r;
}
// Recharger au changement d'équipe et quand un canal de l'équipe change (créé, rejoint…).
const teamRooms = () => Object.values(state.rooms).filter((r) => r.teamId === teamId.value).map((r) => `${r.id}:${r.autoJoin}`).join();
watch([teamId, teamRooms], load, { immediate: true });

// Canaux que l'on peut rattacher : ceux dont on est propriétaire, hors équipe.
const attachable = computed(() =>
  Object.values(state.rooms).filter((r) => r.type !== 'dm' && !r.isTeam && !r.teamId && (r.role === 'owner' || state.me.role === 'admin')),
);

async function go(r) {
  if (r.joined) return openRoom(r.id);
  await attempt(() => joinRoom(r.id));
}
async function patch(r, body) {
  await attempt(() => api.patch(`/teams/${teamId.value}/rooms/${r.id}`, body));
  load();
}
async function attach() {
  if (!pick.value) return;
  await patch({ id: Number(pick.value) }, { inTeam: true });
  pick.value = '';
  adding.value = false;
}
</script>

<template>
  <PanelHead title="Canaux de l'équipe" />
  <div class="panel-body team-panel">
    <div class="team-actions">
      <button v-if="state.me.role !== 'guest'" class="btn small primary" @click="emit('modal', 'newTeamRoom')"><Icon name="plus" :size="14" /> Nouveau canal</button>
      <button v-if="data?.canManage" class="btn small" @click="adding = !adding">Rattacher un canal existant</button>
    </div>
    <form v-if="adding" class="inline-form" @submit.prevent="attach">
      <select v-model="pick" aria-label="Canal à rattacher">
        <option value="" disabled>Choisir un de vos canaux…</option>
        <option v-for="r in attachable" :key="r.id" :value="r.id">#{{ r.name }}</option>
      </select>
      <button class="btn small primary" :disabled="!pick">Rattacher</button>
    </form>
    <p v-if="data && !data.rooms.length" class="muted small">Aucun canal dans cette équipe pour l'instant.</p>
    <ul class="team-rooms">
      <li v-for="r in data?.rooms ?? []" :key="r.id">
        <Icon :name="r.type === 'private' ? 'lock' : 'hash'" :size="16" />
        <span class="team-room-text">
          <strong>{{ r.name }}</strong>
          <small>{{ r.topic || `${r.memberCount} membre${r.memberCount > 1 ? 's' : ''}` }}<template v-if="r.autoJoin"> · automatique</template></small>
        </span>
        <button class="btn small" :class="{ primary: !r.joined }" @click="go(r)">{{ r.joined ? 'Ouvrir' : 'Rejoindre' }}</button>
        <div v-if="data.canManage" class="team-room-admin">
          <label class="check" title="Les membres de l'équipe, présents et à venir, rejoignent ce canal">
            <input type="checkbox" :checked="r.autoJoin" @change="patch(r, { autoJoin: $event.target.checked })" /> Automatique
          </label>
          <button class="link" @click="patch(r, { inTeam: false })">Retirer de l'équipe</button>
        </div>
      </li>
    </ul>
  </div>
</template>
