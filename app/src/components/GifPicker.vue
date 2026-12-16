<script setup>
// Sélecteur de GIF : tendances, puis recherche au fil de la frappe. Un clic envoie le GIF.
import { onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { state } from '../store.js';
import { searchGifs } from '../gifs.js';
import { lang, t } from '../i18n.js';

const emit = defineEmits(['pick', 'close']);
const query = ref('');
const field = ref(null);
const gifs = ref([]);
const next = ref(null);
const loading = ref(false);
const error = ref('');
let run = 0;
let timer = null;

async function load(page = 0) {
  const mine = ++run;
  loading.value = true;
  error.value = '';
  try {
    const r = await searchGifs(state.gifs, query.value, page, lang());
    if (mine !== run) return;
    gifs.value = page ? [...gifs.value, ...r.gifs.filter((g) => !gifs.value.some((x) => x.id === g.id))] : r.gifs;
    next.value = r.next;
  } catch (err) {
    if (mine !== run) return;
    error.value = err.message === 'quota' ? t('Trop de recherches pour le moment : réessayez dans quelques minutes.')
      : err.message === 'cle' ? t("Le fournisseur de GIF refuse la clé : prévenez l'administrateur.")
      : t('Le fournisseur de GIF ne répond pas.');
  } finally {
    if (mine === run) loading.value = false;
  }
}
onMounted(() => {
  field.value?.focus();
  load();
});
watch(query, () => {
  clearTimeout(timer);
  timer = setTimeout(() => load(), 350);
});
onBeforeUnmount(() => clearTimeout(timer));

function onScroll(e) {
  const el = e.target;
  if (next.value !== null && !loading.value && el.scrollTop + el.clientHeight > el.scrollHeight - 200) load(next.value);
}
</script>

<template>
  <div class="emoji-panel gif-panel" @click.stop>
    <input ref="field" v-model="query" class="emoji-search" :aria-label="t('Rechercher un GIF')"
      :placeholder="state.gifs.provider === 'klipy' ? 'Search KLIPY' : t('Rechercher un GIF')" @keydown.esc="emit('close')" />
    <div class="gif-body" @scroll.passive="onScroll">
      <p v-if="error" class="form-error">{{ error }}</p>
      <p v-else-if="!loading && !gifs.length" class="muted">{{ t('Aucun GIF trouvé.') }}</p>
      <div class="gif-grid">
        <button v-for="g in gifs" :key="g.id" type="button" :title="g.title || t('Envoyer ce GIF')" :style="{ aspectRatio: `${g.width} / ${g.height}` }" @click="emit('pick', g)">
          <img :src="g.preview" :alt="g.title" loading="lazy" />
        </button>
      </div>
      <p v-if="loading" class="muted small">{{ t('Chargement…') }}</p>
    </div>
    <p class="gif-credit muted small">{{ state.gifs.provider === 'giphy' ? 'Powered by GIPHY' : 'Powered by KLIPY' }}</p>
  </div>
</template>
