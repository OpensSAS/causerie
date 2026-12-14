<script setup>
// Messages épinglés d'un salon, ou messages mis de côté.
import { computed, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, toast } from '../store.js';
import { t } from '../i18n.js';
import PanelHead from './PanelHead.vue';
import MessageResults from './MessageResults.vue';

const props = defineProps({ kind: String }); // 'pinned' | 'saved'

const list = ref(null);
const title = computed(() => (props.kind === 'pinned' ? t('Messages épinglés') : t('Mis de côté')));
const empty = computed(() => (props.kind === 'pinned'
  ? t("Aucun message épinglé. Les propriétaires et modérateurs épinglent depuis le menu ⋯ d'un message.")
  : t("Rien de côté. Menu ⋯ d'un message, puis « Mettre de côté », pour le retrouver ici.")));

async function load() {
  try {
    const url = props.kind === 'pinned' ? `/rooms/${state.currentRoomId}/pinned` : '/saved';
    list.value = (await api.get(url)).messages;
  } catch (e) {
    toast(e.message);
  }
}

// Recharger quand on change de salon, ou quand une épingle / un « mis de côté » change.
const pinSignature = computed(() =>
  (state.messages[state.currentRoomId]?.items ?? []).filter((m) => m.pinnedAt).map((m) => m.id).join(','));
const savedSignature = computed(() => Object.keys(state.saved).join(','));
watch(() => [state.currentRoomId, props.kind === 'pinned' ? pinSignature.value : savedSignature.value], load, { immediate: true });
// Dans « mis de côté », un message retiré disparaît tout de suite.
const shown = computed(() => (props.kind === 'saved' ? (list.value ?? []).filter((m) => state.saved[m.id]) : list.value ?? []));
</script>

<template>
  <PanelHead :title="title" />
  <div class="panel-body">
    <p v-if="list && !shown.length" class="muted">{{ empty }}</p>
    <MessageResults :messages="shown" :show-room="kind === 'saved'" />
  </div>
</template>
