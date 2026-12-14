<script setup>
// Choix d'une date et heure : raccourcis (dans 1 h, demain 9 h, lundi 9 h) ou date précise.
import { ref } from 'vue';
import Icon from './Icon.vue';
import { t } from '../i18n.js';

const props = defineProps({ title: String, up: Boolean });
const emit = defineEmits(['pick', 'close']);

function at(daysAhead, hour) {
  const d = new Date();
  d.setDate(d.getDate() + daysAhead);
  d.setHours(hour, 0, 0, 0);
  return d.getTime();
}
function nextMonday() {
  const d = new Date();
  const days = ((8 - d.getDay()) % 7) || 7;
  return at(days, 9);
}
const now = new Date();
const presets = [
  { label: t('Dans 20 minutes'), at: () => Date.now() + 20 * 60_000 },
  { label: t('Dans 1 heure'), at: () => Date.now() + 3_600_000 },
  ...(now.getHours() < 17 ? [{ label: t("Aujourd'hui à 18 h"), at: () => at(0, 18) }] : []),
  { label: t('Demain à 9 h'), at: () => at(1, 9) },
  { label: t('Lundi à 9 h'), at: nextMonday },
];

// Valeur par défaut du champ : demain 9 h, au format attendu par <input type="datetime-local">.
const pad = (n) => String(n).padStart(2, '0');
const local = (ms) => { const d = new Date(ms); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`; };
const custom = ref(local(at(1, 9)));

function pickCustom() {
  const ms = new Date(custom.value).getTime();
  if (Number.isFinite(ms)) emit('pick', ms);
}
</script>

<template>
  <div class="popover when-picker" :class="{ up: props.up }" @click.stop>
    <div class="when-title"><Icon name="clock" :size="15" /> {{ title }}</div>
    <button v-for="p in presets" :key="p.label" @click="emit('pick', p.at())">{{ p.label }}</button>
    <form class="when-custom" @submit.prevent="pickCustom">
      <input v-model="custom" type="datetime-local" required />
      <button class="btn small primary">OK</button>
    </form>
    <button class="when-cancel" @click="emit('close')">{{ t('Annuler') }}</button>
  </div>
</template>
