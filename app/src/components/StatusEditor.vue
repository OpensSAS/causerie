<script setup>
/** Statut personnalisé : emoji, message et fin automatique (« En réunion » pendant 1 h…). */
import { computed, ref } from 'vue';
import { state, attempt, toast, setStatus } from '../store.js';
import { t, dateLocale } from '../i18n.js';
import EmojiPicker from './EmojiPicker.vue';
import Emoji from './Emoji.vue';

const emit = defineEmits(['done']);
const PRESETS = [
  ['📅', t('En réunion'), 60], ['🚆', t('En déplacement'), 'today'], ['🏠', t('En télétravail'), 'today'],
  ['🍽️', t('En pause déjeuner'), 60], ['🤒', t('Malade'), 'today'], ['🌴', t('En congés'), 'week'],
];
const DURATIONS = [[0, t('Ne pas effacer')], [30, t('30 minutes')], [60, t('1 heure')], [240, t('4 heures')], ['today', t("Aujourd'hui")], ['week', t('Cette semaine')]];

const emoji = ref(state.me.statusEmoji || '');
const text = ref(state.me.statusText || '');
const duration = ref(0);
const picking = ref(false);
const busy = ref(false);

/** Fin du statut (ms) pour la durée choisie ; null : sans fin. */
function until(d) {
  const now = new Date();
  if (d === 'today') return new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 59).getTime();
  if (d === 'week') {
    const sunday = new Date(now.getFullYear(), now.getMonth(), now.getDate() + ((7 - now.getDay()) % 7), 23, 59, 59);
    return sunday.getTime();
  }
  return d ? Date.now() + d * 60_000 : null;
}
const currentEnd = computed(() => (state.me.statusUntil ? new Date(state.me.statusUntil).toLocaleString(dateLocale(), { weekday: 'long', hour: '2-digit', minute: '2-digit' }) : ''));

function preset([e, t, d]) {
  emoji.value = e;
  text.value = t;
  duration.value = d;
}
async function save(clear = false) {
  busy.value = true;
  const ok = await attempt(async () => {
    await setStatus(clear
      ? { statusText: '', statusEmoji: '' }
      : { statusText: text.value, statusEmoji: text.value ? emoji.value : '', statusUntil: text.value ? until(duration.value) ?? 0 : 0 });
    return true;
  });
  busy.value = false;
  if (ok) {
    toast(clear ? t('Statut effacé') : t('Statut enregistré'), 'info');
    if (clear) {
      emoji.value = '';
      text.value = '';
    }
    emit('done');
  }
}
</script>

<template>
  <form class="form status-editor" @submit.prevent="save()">
    <div class="status-line">
      <button type="button" class="status-emoji-btn" :title="emoji ? t('Changer l’emoji') : t('Choisir un emoji')" @click="picking = !picking">
        <Emoji v-if="emoji" :value="emoji" /><span v-else class="muted">🙂</span>
      </button>
      <input v-model="text" maxlength="100" :placeholder="t('Votre statut (ex. En réunion)')" :aria-label="t('Message de statut')" />
    </div>
    <EmojiPicker v-if="picking" class="status-picker" @pick="emoji = $event; picking = false" @close="picking = false" />
    <div class="status-presets">
      <button v-for="p in PRESETS" :key="p[1]" type="button" class="chip" @click="preset(p)"><Emoji :value="p[0]" /> {{ p[1] }}</button>
    </div>
    <label>{{ t('Effacer après') }}
      <select v-model="duration">
        <option v-for="d in DURATIONS" :key="d[0]" :value="d[0]">{{ d[1] }}</option>
      </select>
    </label>
    <p v-if="state.me.statusText && currentEnd" class="muted small">{{ t('Le statut actuel s’efface {date}.', { date: currentEnd }) }}</p>
    <div class="form-actions">
      <button v-if="state.me.statusText" type="button" class="btn" :disabled="busy" @click="save(true)">{{ t('Effacer le statut') }}</button>
      <button class="btn primary" :disabled="busy || !text.trim()">{{ t('Enregistrer') }}</button>
    </div>
  </form>
</template>
