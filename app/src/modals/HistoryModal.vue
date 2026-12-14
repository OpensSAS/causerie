<script setup>
import { onMounted, ref } from 'vue';
import { api } from '../api.js';
import { attempt } from '../store.js';
import { renderMarkdown } from '../markdown.js';
import { formatDateTime } from '../format.js';
import Modal from './Modal.vue';
import { t } from '../i18n.js';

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
  <Modal :title="t('Historique des modifications')" @close="emit('close')">
    <p v-if="!versions" class="muted">{{ t('Chargement…') }}</p>
    <ol v-else class="history">
      <li v-for="(v, i) in versions" :key="i" :class="{ current: v.current }">
        <div class="history-head">
          <strong>{{ v.current ? t('Version actuelle') : t('Version {n}', { n: versions.length - i }) }}</strong>
          <span class="muted small">{{ formatDateTime(v.writtenAt) }}</span>
        </div>
        <div v-if="v.body" class="message-body" v-html="renderMarkdown(v.body)" />
        <p v-else class="muted small">{{ t('(texte vide, fichiers seuls)') }}</p>
      </li>
    </ol>
  </Modal>
</template>
