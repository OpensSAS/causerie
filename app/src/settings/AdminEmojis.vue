<script setup>
/** Emoji personnalisés : images utilisables dans les messages et les réactions avec :nom:. */
import { ref } from 'vue';
import { api, absolute } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { setCustomEmojis } from '../custom-emoji.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

const name = ref('');
const file = ref(null);
const input = ref(null);
const busy = ref(false);

function pick(e) {
  file.value = e.target.files?.[0] ?? null;
  // Nom proposé d'après le fichier : « party-parrot.gif » → « party-parrot ».
  if (file.value && !name.value) {
    name.value = file.value.name.replace(/\.[^.]+$/, '').toLowerCase().replace(/[^a-z0-9_-]+/g, '_').slice(0, 40);
  }
}
async function add() {
  if (!file.value || !name.value) return;
  busy.value = true;
  const form = new FormData();
  form.append('name', name.value);
  form.append('file', file.value);
  const ok = await attempt(async () => {
    state.emojis = (await api.post('/admin/emojis', form)).emojis;
    setCustomEmojis(state.emojis);
    return true;
  });
  busy.value = false;
  if (ok) {
    toast(t(':{nom}: ajouté', { nom: name.value }), 'info');
    name.value = '';
    file.value = null;
    if (input.value) input.value.value = '';
  }
}
async function remove(e) {
  if (!confirm(t('Supprimer :{nom}: ? Il s’affichera en texte dans les anciens messages.', { nom: e.name }))) return;
  await attempt(async () => {
    state.emojis = (await api.del(`/admin/emojis/${e.id}`)).emojis;
    setCustomEmojis(state.emojis);
  });
}
</script>

<template>
  <i18n-t keypath="Image PNG, JPEG, GIF (animée ou non) ou WebP, 512 Ko au plus, de préférence carrée. On l’utilise en tapant {code} dans un message, ou depuis le sélecteur d’emoji." tag="p" class="muted small" scope="global">
    <template #code><code>:{{ t('nom') }}:</code></template>
  </i18n-t>
  <form class="inline-form" @submit.prevent="add">
    <input ref="input" type="file" accept="image/png,image/jpeg,image/gif,image/webp" :aria-label="t('Image')" @change="pick" />
    <input v-model="name" maxlength="40" :placeholder="t('nom (minuscules, chiffres, _ ou -)')" :aria-label="t('Nom')" />
    <button class="btn primary" :disabled="busy || !file || !name">{{ t('Ajouter') }}</button>
  </form>
  <p v-if="!state.emojis.length" class="muted">{{ t('Aucun emoji personnalisé pour l’instant.') }}</p>
  <ul v-else class="emoji-admin-list">
    <li v-for="e in state.emojis" :key="e.id">
      <img :src="absolute(e.url)" :alt="e.name" />
      <span><code>:{{ e.name }}:</code><small class="muted">{{ e.createdBy ?? '' }} · {{ formatDateTime(e.createdAt) }}</small></span>
      <button class="link danger" @click="remove(e)">{{ t('Supprimer') }}</button>
    </li>
  </ul>
</template>
