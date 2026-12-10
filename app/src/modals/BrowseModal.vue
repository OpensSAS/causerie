<script setup>
import { computed, onMounted, ref } from 'vue';
import { api } from '../api.js';
import { openRoom, joinRoom, attempt, toast } from '../store.js';
import Modal from './Modal.vue';
import Icon from '../components/Icon.vue';

const emit = defineEmits(['close']);
const rooms = ref(null);
const filter = ref('');

onMounted(() => api.get('/rooms/browse').then((r) => (rooms.value = r.rooms)).catch((e) => toast(e.message)));

const list = computed(() => {
  const f = filter.value.toLowerCase();
  return (rooms.value ?? []).filter((r) => !f || r.name.includes(f) || r.topic.toLowerCase().includes(f));
});

function open(r) {
  openRoom(r.id);
  emit('close');
}

async function join(r) {
  await attempt(() => joinRoom(r.id));
  emit('close');
}
</script>

<template>
  <Modal title="Canaux publics" @close="emit('close')">
    <input v-model="filter" class="search-input" autofocus placeholder="Filtrer" />
    <p v-if="rooms && !list.length" class="muted">Aucun canal.</p>
    <ul class="browse-list">
      <li v-for="r in list" :key="r.id">
        <Icon name="hash" />
        <span><strong>{{ r.name }}</strong><small>{{ r.topic || 'Pas de sujet' }} · {{ r.memberCount }} membre{{ r.memberCount > 1 ? 's' : '' }}</small></span>
        <button v-if="r.joined" class="btn small" @click="open(r)">Ouvrir</button>
        <button v-else class="btn small primary" @click="join(r)">Rejoindre</button>
      </li>
    </ul>
  </Modal>
</template>
