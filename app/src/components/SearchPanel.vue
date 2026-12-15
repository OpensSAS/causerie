<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, toast } from '../store.js';
import { t } from '../i18n.js';
import PanelHead from './PanelHead.vue';
import MessageResults from './MessageResults.vue';

const props = defineProps({ roomId: { type: Number, default: null }, query: { type: String, default: '' } });

const query = ref(props.query);
const scope = ref(props.roomId ? 'room' : 'all');
// Filtres : auteur, période, avec fichier.
const author = ref('');
const period = ref('');
const hasFile = ref(false);
const results = ref(null);
let timer;
let searchId = 0;
const field = ref(null);
onMounted(() => field.value?.focus());

const people = computed(() =>
  Object.values(state.users).filter((u) => !u.disabled).sort((a, b) => a.displayName.localeCompare(b.displayName, 'fr')));
const DAY = 86400000;
const PERIODS = { '7': 7 * DAY, '30': 30 * DAY, '365': 365 * DAY };
const filtered = computed(() => !!(author.value || period.value || hasFile.value));

watch([query, scope, author, period, hasFile, () => state.currentRoomId], () => {
  clearTimeout(timer);
  const q = query.value.trim();
  if (!q && !filtered.value) {
    results.value = null;
    return;
  }
  timer = setTimeout(() => {
    const params = new URLSearchParams({ q });
    if (scope.value === 'room' && state.currentRoomId) params.set('roomId', state.currentRoomId);
    if (author.value) params.set('userId', author.value);
    if (period.value) params.set('after', Date.now() - PERIODS[period.value]);
    if (hasFile.value) params.set('hasFile', 'true');
    // Seule la réponse à la dernière recherche compte (les réponses peuvent arriver dans le désordre).
    const ticket = ++searchId;
    api.get(`/search?${params}`)
      .then((r) => ticket === searchId && (results.value = r.results))
      .catch((e) => toast(e.message));
  }, 250);
}, { immediate: true });
onBeforeUnmount(() => clearTimeout(timer));

function clearFilters() {
  author.value = '';
  period.value = '';
  hasFile.value = false;
}
</script>

<template>
  <PanelHead :title="t('Recherche')" />
  <div class="panel-body">
    <input ref="field" v-model="query" class="search-input" :placeholder="t('Rechercher dans les messages')" />
    <div class="segmented">
      <button :class="{ active: scope === 'room' }" :disabled="!state.currentRoomId" @click="scope = 'room'">{{ t('Cette conversation') }}</button>
      <button :class="{ active: scope === 'all' }" @click="scope = 'all'">{{ t('Partout') }}</button>
    </div>
    <div class="search-filters">
      <select v-model="author" :aria-label="t('Auteur')">
        <option value="">{{ t('Tous les auteurs') }}</option>
        <option v-for="u in people" :key="u.id" :value="u.id">{{ u.displayName }}</option>
      </select>
      <select v-model="period" :aria-label="t('Période')">
        <option value="">{{ t('Toutes les dates') }}</option>
        <option value="7">{{ t('7 derniers jours') }}</option>
        <option value="30">{{ t('30 derniers jours') }}</option>
        <option value="365">{{ t('Cette année') }}</option>
      </select>
      <label class="check"><input v-model="hasFile" type="checkbox" /> {{ t('Avec fichier') }}</label>
      <button v-if="filtered" class="link-btn" @click="clearFilters">{{ t('Effacer les filtres') }}</button>
    </div>
    <p v-if="results && !results.length" class="muted">{{ t('Aucun résultat.') }}</p>
    <MessageResults :messages="results ?? []" />
  </div>
</template>
