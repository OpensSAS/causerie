<script setup>
/** Rétention : suppression automatique des anciens messages et fichiers. */
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast, openRoom } from '../store.js';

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
  if (form.enabled && !confirm(`Les messages de plus de ${form.days} jours seront supprimés définitivement, chaque heure. Continuer ?`)) return;
  const ok = await attempt(async () => {
    data.value = await api.put('/admin/retention', {
      enabled: form.enabled, days: Number(form.days), dmDays: form.dmSeparate ? Number(form.dmDays) : null,
      keepPinned: form.keepPinned, filesOnly: form.filesOnly,
    });
    return true;
  });
  if (ok) toast('Réglages enregistrés', 'info');
}
async function runNow() {
  if (!confirm('Supprimer dès maintenant ce qui a dépassé sa durée de conservation ?')) return;
  running.value = true;
  await attempt(async () => {
    const r = await api.post('/admin/retention/run');
    toast(`${r.messages} message(s) et ${r.files} fichier(s) supprimés`, 'info');
  });
  running.value = false;
}
function go(id) {
  openRoom(id);
  emit('close');
}
</script>

<template>
  <p v-if="!data" class="muted">Chargement…</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <p class="muted small">Les messages plus anciens que la durée choisie sont supprimés définitivement, avec leurs fichiers,
      une fois par heure. Un fil encore actif garde son premier message.</p>
    <label class="check"><input v-model="form.enabled" type="checkbox" /> Supprimer automatiquement les anciens messages</label>
    <label>Durée de conservation (jours)<input v-model="form.days" type="number" min="1" max="36500" :disabled="!form.enabled" /></label>
    <label class="check"><input v-model="form.dmSeparate" type="checkbox" :disabled="!form.enabled" /> Une autre durée pour les messages directs</label>
    <label v-if="form.dmSeparate">Messages directs (jours)<input v-model="form.dmDays" type="number" min="1" max="36500" :disabled="!form.enabled" /></label>
    <label class="check"><input v-model="form.keepPinned" type="checkbox" /> Garder les messages épinglés</label>
    <label class="check"><input v-model="form.filesOnly" type="checkbox" /> Ne supprimer que les fichiers joints (le texte reste)</label>
    <div class="form-actions">
      <button type="button" class="btn" :disabled="running" @click="runNow">Purger maintenant</button>
      <button class="btn primary">Enregistrer</button>
    </div>
    <h3>Canaux avec leur propre durée</h3>
    <p class="muted small">Elle se règle dans les paramètres du canal (roue dentée), par un administrateur,
      et s’applique même si la suppression automatique générale est désactivée.</p>
    <p v-if="!data.rooms.length" class="muted small">Aucun.</p>
    <ul v-else class="plain-list">
      <li v-for="r in data.rooms" :key="r.id">
        <button type="button" class="link" @click="go(r.id)">{{ r.name }}</button> :
        {{ r.days === 0 ? 'tout est gardé' : `${r.days} jours` }}
      </li>
    </ul>
  </form>
</template>
