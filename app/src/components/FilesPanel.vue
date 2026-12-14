<script setup>
// Fichiers partagés dans le salon ouvert : images en vignettes, documents en liste.
import { ref, watch } from 'vue';
import { api, absolute } from '../api.js';
import { state, toast, jumpToMessage, attempt } from '../store.js';
import { formatDateTime, formatSize } from '../format.js';
import { t } from '../i18n.js';
import PanelHead from './PanelHead.vue';
import Icon from './Icon.vue';

const kind = ref('');
const files = ref(null);
const hasMore = ref(false);
const loading = ref(false);

async function load(more = false) {
  if (loading.value) return;
  loading.value = true;
  const roomId = state.currentRoomId;
  try {
    const params = new URLSearchParams();
    if (kind.value) params.set('kind', kind.value);
    if (more && files.value?.length) params.set('before', files.value.at(-1).id);
    const r = await api.get(`/rooms/${roomId}/files?${params}`);
    if (roomId !== state.currentRoomId) return;
    files.value = more ? [...files.value, ...r.files] : r.files;
    hasMore.value = r.hasMore;
  } catch (e) {
    toast(e.message);
  } finally {
    loading.value = false;
  }
}

// Recharger au changement de salon, de filtre, ou quand des messages arrivent.
const count = () => (state.messages[state.currentRoomId]?.items ?? []).reduce((n, m) => n + m.attachments.length, 0);
watch([() => state.currentRoomId, kind, count], () => load(), { immediate: true });

const isImage = (f) => f.mime.startsWith('image/') && f.mime !== 'image/svg+xml';
const goTo = (f) => attempt(() => jumpToMessage({ id: f.messageId, roomId: state.currentRoomId, parentId: null }));
</script>

<template>
  <PanelHead :title="t('Fichiers')" />
  <div class="panel-body">
    <div class="segmented">
      <button :class="{ active: kind === '' }" @click="kind = ''">{{ t('Tout') }}</button>
      <button :class="{ active: kind === 'images' }" @click="kind = 'images'">{{ t('Images') }}</button>
      <button :class="{ active: kind === 'documents' }" @click="kind = 'documents'">{{ t('Documents') }}</button>
    </div>
    <p v-if="files && !files.length" class="muted">{{ t("Aucun fichier partagé ici pour l'instant.") }}</p>
    <div class="file-gallery">
      <div v-for="f in files ?? []" :key="f.id" class="gallery-item" :class="{ image: isImage(f) }">
        <a :href="absolute(f.url)" target="_blank" rel="noreferrer" :title="f.filename">
          <img v-if="isImage(f)" :src="absolute(f.url)" :alt="f.filename" loading="lazy" />
          <span v-else class="gallery-doc"><Icon name="file" :size="20" /><strong>{{ f.filename }}</strong></span>
        </a>
        <button class="gallery-meta" :title="t('Voir le message')" @click="goTo(f)">
          {{ f.author || '?' }} · {{ formatDateTime(f.createdAt) }}<template v-if="!isImage(f)"> · {{ formatSize(f.size) }}</template>
        </button>
      </div>
    </div>
    <button v-if="hasMore" class="btn load-more" :disabled="loading" @click="load(true)">{{ t('Plus de fichiers') }}</button>
  </div>
</template>
