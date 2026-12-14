<script setup>
// Sélecteur d'emojis : recherche en français, récents, catégories.
import { computed, onMounted, ref } from 'vue';
import { EMOJI_CATEGORIES, searchEmojis, recentEmojis, rememberEmoji } from '../emojis.js';
import { QUICK_EMOJIS } from '../format.js';
import { state } from '../store.js';
import Emoji from './Emoji.vue';
import { t } from '../i18n.js';

const emit = defineEmits(['pick', 'close']);
const query = ref('');
const field = ref(null);
const body = ref(null);
onMounted(() => field.value?.focus());

const recent = recentEmojis();
// Emoji personnalisés : « :nom: », cherchés par leur nom.
const custom = computed(() => state.emojis.map((e) => ({ emoji: `:${e.name}:`, words: e.name })));
const results = computed(() => {
  const q = query.value.trim().toLowerCase().replace(/:/g, '');
  return [...custom.value.filter((e) => q && e.words.includes(q)), ...searchEmojis(query.value)];
});
const sections = computed(() => [
  { name: t('Récents'), emojis: (recent.length ? recent : QUICK_EMOJIS).map((emoji) => ({ emoji, words: '' })) },
  ...(custom.value.length ? [{ name: t('Personnalisés'), emojis: custom.value }] : []),
  ...EMOJI_CATEGORIES,
]);

function pick(emoji) {
  rememberEmoji(emoji);
  emit('pick', emoji);
}

function onKey(e) {
  if (e.key === 'Escape') emit('close');
  if (e.key === 'Enter' && results.value.length) {
    e.preventDefault();
    pick(results.value[0].emoji);
  }
}

function jump(i) {
  body.value?.querySelectorAll('.emoji-section')[i]?.scrollIntoView({ block: 'start' });
}
</script>

<template>
  <div class="emoji-panel" @click.stop>
    <input ref="field" v-model="query" class="emoji-search" :placeholder="t('Rechercher (ex. merci, feu, café)')" @keydown="onKey" />
    <div v-if="!query" class="emoji-tabs">
      <button v-for="(s, i) in sections" :key="s.name" :title="s.name" @click="jump(i)"><Emoji :value="s.emojis[0]?.emoji" /></button>
    </div>
    <div ref="body" class="emoji-body">
      <template v-if="query">
        <p v-if="!results.length" class="muted">{{ t('Aucun emoji trouvé.') }}</p>
        <div class="emoji-grid">
          <button v-for="e in results" :key="e.emoji" :title="e.words" @click="pick(e.emoji)"><Emoji :value="e.emoji" /></button>
        </div>
      </template>
      <section v-for="s in sections" v-else :key="s.name" class="emoji-section">
        <h6>{{ s.name }}</h6>
        <div class="emoji-grid">
          <button v-for="e in s.emojis" :key="e.emoji" :title="e.words" @click="pick(e.emoji)"><Emoji :value="e.emoji" /></button>
        </div>
      </section>
    </div>
  </div>
</template>
