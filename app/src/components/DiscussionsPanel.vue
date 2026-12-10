<script setup>
/** Discussions du salon ouvert : les ouvrir, rejoindre celles qui sont publiques, en lancer une. */
import { computed, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, openRoom, joinRoom, attempt, startDiscussion } from '../store.js';
import { formatShort } from '../format.js';
import PanelHead from './PanelHead.vue';
import Icon from './Icon.vue';

const list = ref(null);
const roomId = computed(() => state.currentRoomId);
async function load() {
  const id = roomId.value;
  const r = await api.get(`/rooms/${id}/discussions`).catch(() => null);
  if (id === roomId.value) list.value = r?.discussions ?? [];
}
// Recharger quand une discussion de ce salon apparaît ou bouge.
const mine = () => Object.values(state.rooms).filter((r) => r.parentId === roomId.value).map((r) => `${r.id}:${r.lastMessageAt}`).join();
watch([roomId, mine], load, { immediate: true });

async function go(d) {
  if (d.joined && state.rooms[d.id]) return openRoom(d.id);
  await attempt(() => joinRoom(d.id));
}
</script>

<template>
  <PanelHead title="Discussions" />
  <div class="panel-body team-panel">
    <div class="team-actions">
      <button class="btn small primary" @click="startDiscussion()"><Icon name="plus" :size="14" /> Nouvelle discussion</button>
    </div>
    <p v-if="list && !list.length" class="muted small">Aucune discussion dans ce salon pour l'instant.
      Lancez-en une ici, ou depuis le menu « … » d'un message.</p>
    <ul class="team-rooms">
      <li v-for="d in list ?? []" :key="d.id">
        <Icon :name="d.type === 'private' ? 'lock' : 'discussion'" :size="16" />
        <span class="team-room-text">
          <strong>{{ d.name }}</strong>
          <small>{{ d.messageCount }} message{{ d.messageCount > 1 ? 's' : '' }} · {{ d.memberCount }} membre{{ d.memberCount > 1 ? 's' : '' }}
            <template v-if="d.lastAt"> · {{ formatShort(d.lastAt) }}</template><template v-if="d.createdBy"> · par {{ d.createdBy }}</template></small>
        </span>
        <button class="btn small" :class="{ primary: !d.joined }" @click="go(d)">{{ d.joined ? 'Ouvrir' : 'Rejoindre' }}</button>
      </li>
    </ul>
  </div>
</template>
