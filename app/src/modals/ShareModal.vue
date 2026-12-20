<script setup>
// Partage reçu d'une autre application (Android) : on choisit la conversation ; le texte et
// les fichiers sont déposés dans sa zone de saisie, prêts à être relus puis envoyés.
import { computed, ref } from 'vue';
import { state, openRoom, attempt } from '../store.js';
import Modal from './Modal.vue';
import Icon from '../components/Icon.vue';
import { formatSize } from '../format.js';
import { t } from '../i18n.js';

const emit = defineEmits(['close']);
const share = computed(() => state.share);
const filter = ref('');
const rooms = computed(() => {
  const f = filter.value.trim().toLowerCase();
  return Object.values(state.rooms)
    .filter((r) => !r.archived && (!f || r.name?.toLowerCase().includes(f)))
    .sort((a, b) => b.lastMessageAt - a.lastMessageAt)
    .slice(0, 60);
});

function cancel() {
  state.share = null;
  emit('close');
}
async function pick(room) {
  const s = state.share;
  if (!s) return emit('close');
  await attempt(async () => {
    await openRoom(room.id);
    state.shareFor = { roomId: room.id, text: s.text, files: s.files };
    state.share = null;
    emit('close');
  });
}
</script>

<template>
  <Modal :title="t('Partager dans Causerie')" @close="cancel">
    <div v-if="share" class="share-preview">
      <p v-if="share.text" class="share-text">{{ share.text }}</p>
      <ul v-if="share.files.length">
        <li v-for="(f, i) in share.files" :key="i"><Icon name="file" :size="16" /> {{ f.name }} <small class="muted">{{ formatSize(f.size) }}</small></li>
      </ul>
      <p v-if="share.skipped" class="notice">{{ t("{n} fichier n'a pas pu être lu | {n} fichiers n'ont pas pu être lus", share.skipped) }}</p>
    </div>
    <input v-model="filter" class="search-input" :placeholder="t('Chercher une conversation')" />
    <ul class="browse-list pick-list">
      <li v-for="r in rooms" :key="r.id" @click="pick(r)">
        <Icon :name="r.type === 'dm' ? 'user' : r.type === 'private' ? 'lock' : 'hash'" :size="18" />
        <span><strong>{{ r.name }}</strong></span>
      </li>
      <li v-if="!rooms.length" class="muted">{{ t('Aucune conversation') }}</li>
    </ul>
    <small class="muted">{{ t("Rien n'est envoyé tout de suite : vous relisez puis vous envoyez.") }}</small>
  </Modal>
</template>
