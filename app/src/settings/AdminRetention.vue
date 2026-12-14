<script setup>
/** Rétention : suppression automatique des anciens messages et fichiers. */
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast, openRoom } from '../store.js';
import { t } from '../i18n.js';

const emit = defineEmits(['close']);
const data = ref(null);
const form = reactive({ enabled: false, days: 365, dmSeparate: false, dmDays: 90, keepPinned: true, filesOnly: false });
const running = ref(false);

async function load() {
  await attempt(async () => {
    data.value = await api.get('/admin/retention');
    const s = data.value.settings;
    Object.assign(form, { ...s, dmSeparate: s.dmDays != null, dmDays: s.dmDays ?? 90 });
  });
}
onMounted(load);

async function save() {
  if (form.enabled && !confirm(t('Les messages de plus de {jours} jours seront supprimés définitivement, chaque heure. Continuer ?', { jours: form.days }))) return;
  const ok = await attempt(async () => {
    data.value = await api.put('/admin/retention', {
      enabled: form.enabled, days: Number(form.days), dmDays: form.dmSeparate ? Number(form.dmDays) : null,
      keepPinned: form.keepPinned, filesOnly: form.filesOnly,
    });
    return true;
  });
  if (ok) toast(t('Réglages enregistrés'), 'info');
}
async function runNow() {
  if (!confirm(t('Supprimer dès maintenant ce qui a dépassé sa durée de conservation ?'))) return;
  running.value = true;
  await attempt(async () => {
    const r = await api.post('/admin/retention/run');
    toast(t('{messages} message(s) et {fichiers} fichier(s) supprimés', { messages: r.messages, fichiers: r.files }), 'info');
  });
  running.value = false;
}
function go(id) {
  openRoom(id);
  emit('close');
}
</script>

<template>
  <p v-if="!data" class="muted">{{ t('Chargement…') }}</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <p class="muted small">{{ t('Les messages plus anciens que la durée choisie sont supprimés définitivement, avec leurs fichiers, une fois par heure. Un fil encore actif garde son premier message.') }}</p>
    <label class="check"><input v-model="form.enabled" type="checkbox" /> {{ t('Supprimer automatiquement les anciens messages') }}</label>
    <label>{{ t('Durée de conservation (jours)') }}<input v-model="form.days" type="number" min="1" max="36500" :disabled="!form.enabled" /></label>
    <label class="check"><input v-model="form.dmSeparate" type="checkbox" :disabled="!form.enabled" /> {{ t('Une autre durée pour les messages directs') }}</label>
    <label v-if="form.dmSeparate">{{ t('Messages directs (jours)') }}<input v-model="form.dmDays" type="number" min="1" max="36500" :disabled="!form.enabled" /></label>
    <label class="check"><input v-model="form.keepPinned" type="checkbox" /> {{ t('Garder les messages épinglés') }}</label>
    <label class="check"><input v-model="form.filesOnly" type="checkbox" /> {{ t('Ne supprimer que les fichiers joints (le texte reste)') }}</label>
    <div class="form-actions">
      <button type="button" class="btn" :disabled="running" @click="runNow">{{ t('Purger maintenant') }}</button>
      <button class="btn primary">{{ t('Enregistrer') }}</button>
    </div>
    <h3>{{ t('Canaux avec leur propre durée') }}</h3>
    <p class="muted small">{{ t('Elle se règle dans les paramètres du canal (roue dentée), par un administrateur, et s’applique même si la suppression automatique générale est désactivée.') }}</p>
    <p v-if="!data.rooms.length" class="muted small">{{ t('Aucun.') }}</p>
    <ul v-else class="plain-list">
      <i18n-t v-for="r in data.rooms" :key="r.id" keypath="{nom} : {valeur}" tag="li" scope="global">
        <template #nom><button type="button" class="link" @click="go(r.id)">{{ r.name }}</button></template>
        <template #valeur>{{ r.days === 0 ? t('tout est gardé') : t('{n} jour | {n} jours', r.days) }}</template>
      </i18n-t>
    </ul>
  </form>
</template>
