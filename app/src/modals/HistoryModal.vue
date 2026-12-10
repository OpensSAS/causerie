<script setup>
import { onMounted, ref } from 'vue';
import { api } from '../api.js';
import { attempt } from '../store.js';
import { renderMarkdown } from '../markdown.js';
import { formatDateTime } from '../format.js';
import Modal from './Modal.vue';

const props = defineProps({ messageId: Number });
const emit = defineEmits(['close']);
const versions = ref(null);

onMounted(() =>
  attempt(async () => {
    const { versions: old, current } = await api.get(`/messages/${props.messageId}/history`);
    // La plus récente en haut.
    versions.value = [{ ...current, current: true }, ...old.slice().reverse()];
  }),
);
</script>

<template>
  <Modal title="Historique des modifications" @close="emit('close')">
    <p v-if="!versions" class="muted">Chargement…</p>
    <ol v-else class="history">
      <li v-for="(v, i) in versions" :key="i" :class="{ current: v.current }">
        <div class="history-head">
          <strong>{{ v.current ? 'Version actuelle' : `Version ${versions.length - i}` }}</strong>
          <span class="muted small">{{ formatDateTime(v.writtenAt) }}</span>
        </div>
        <div v-if="v.body" class="message-body" v-html="renderMarkdown(v.body)" />
        <p v-else class="muted small">(texte vide, fichiers seuls)</p>
      </li>
    </ol>
  </Modal>
</template>
