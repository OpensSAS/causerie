<script setup>
import { computed, onMounted, reactive, ref } from 'vue';
import { api, absolute } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

const hooks = ref(null);
const blank = () => ({ kind: 'in', roomId: '', name: '', url: '', triggerWords: '' });
const form = reactive(blank());
const shown = reactive({}); // secrets affichés

// Canaux (pas les messages directs), par ordre alphabétique.
const channels = computed(() =>
  Object.values(state.rooms).filter((r) => r.type !== 'dm').sort((a, b) => a.name.localeCompare(b.name)),
);

const load = () => attempt(async () => (hooks.value = (await api.get('/admin/webhooks')).webhooks));
onMounted(load);

async function create() {
  const ok = await attempt(async () => {
    await api.post('/admin/webhooks', { ...form, roomId: Number(form.roomId) });
    return true;
  });
  if (ok) {
    Object.assign(form, blank());
    load();
  }
}

async function patch(h, data) {
  const ok = await attempt(async () => {
    const { webhook } = await api.patch(`/admin/webhooks/${h.id}`, data);
    Object.assign(h, webhook);
    return true;
  });
  return ok;
}

async function remove(h) {
  if (!confirm(t('Supprimer le webhook « {nom} » ? Les messages déjà publiés restent.', { nom: h.name }))) return;
  await attempt(() => api.del(`/admin/webhooks/${h.id}`));
  load();
}

async function regenerate(h) {
  const question = h.kind === 'in'
    ? t("Générer l'adresse à nouveau ? L'ancien ne fonctionnera plus.")
    : t("Générer le secret à nouveau ? L'ancien ne fonctionnera plus.");
  if (!confirm(question)) return;
  if (await patch(h, { regenerate: true })) shown[h.id] = true;
}

async function test(h) {
  await attempt(async () => {
    const { status } = await api.post(`/admin/webhooks/${h.id}/test`);
    toast(t("Réponse de l'outil : {status}", { status }), status.startsWith('2') ? 'info' : undefined);
    load();
  });
}

async function copy(text) {
  await navigator.clipboard.writeText(text);
  toast(t('Copié'), 'info');
}

const fullUrl = (h) => absolute(h.path);
</script>

<template>
  <form class="form inline-form" @submit.prevent="create">
    <h4>{{ t('Nouveau webhook') }}</h4>
    <select v-model="form.kind" :aria-label="t('Type')">
      <option value="in">{{ t('Entrant : un outil publie dans un canal') }}</option>
      <option value="out">{{ t('Sortant : prévenir un outil à chaque message') }}</option>
    </select>
    <select v-model="form.roomId" required :aria-label="t('Canal')">
      <option value="" disabled>{{ t('Canal…') }}</option>
      <option v-for="r in channels" :key="r.id" :value="r.id">#{{ r.name }}</option>
    </select>
    <input v-model="form.name" :placeholder="t('Nom affiché (ex. Supervision)')" maxlength="80" required />
    <template v-if="form.kind === 'out'">
      <input v-model="form.url" type="url" :placeholder="t('Adresse de l\'outil (https://…)')" required />
      <input v-model="form.triggerWords" :placeholder="t('Mots déclencheurs (facultatif, ex. !meteo, !aide)')" />
    </template>
    <button class="btn primary">{{ t('Créer') }}</button>
  </form>
  <i18n-t keypath="{entrant} : l'outil envoie {post} à l'adresse donnée, avec {corps} (champs facultatifs : {username}, {parentId} pour répondre dans un fil). {sortant} : chaque message du canal est envoyé en JSON, signé par l'en-tête {entete} (HMAC du corps avec le secret). Si l'outil répond {reponse}, la réponse est publiée dans le canal ou le fil." tag="p" class="muted small" scope="global">
    <template #entrant><strong>{{ t('Entrant') }}</strong></template>
    <template #post><code>POST</code></template>
    <template #corps><code>{"text": "…"}</code></template>
    <template #username><code>username</code></template>
    <template #parentId><code>parentId</code></template>
    <template #sortant><strong>{{ t('Sortant') }}</strong></template>
    <template #entete><code>X-Causerie-Signature: sha256=…</code></template>
    <template #reponse><code>{"text": "…"}</code></template>
  </i18n-t>

  <p v-if="hooks && !hooks.length" class="muted">{{ t("Aucun webhook pour l'instant.") }}</p>
  <ul v-else class="hook-list">
    <li v-for="h in hooks ?? []" :key="h.id" :class="{ disabled: !h.enabled }">
      <div class="hook-head">
        <span class="room-badge">{{ h.kind === 'in' ? t('Entrant') : t('Sortant') }}</span>
        <strong>{{ h.name }}</strong> <span class="muted">{{ t('dans #{canal}', { canal: h.roomName }) }}</span>
        <label class="check hook-enabled"><input type="checkbox" :checked="h.enabled" @change="patch(h, { enabled: $event.target.checked })" /> {{ t('Actif') }}</label>
      </div>
      <div v-if="h.kind === 'in'" class="hook-line">
        <span class="muted small">{{ t('Adresse') }}</span>
        <code class="hook-secret">{{ shown[h.id] ? fullUrl(h) : fullUrl(h).replace(/[^/]+$/, '••••••••') }}</code>
        <button class="btn small" @click="shown[h.id] = !shown[h.id]">{{ shown[h.id] ? t('Masquer') : t('Afficher') }}</button>
        <button class="btn small" @click="copy(fullUrl(h))">{{ t('Copier') }}</button>
      </div>
      <template v-else>
        <div class="hook-line"><span class="muted small">{{ t('Envoie à') }}</span> <code>{{ h.url }}</code>
          <span v-if="h.triggerWords" class="muted small">· {{ t('seulement si le message commence par {mots}', { mots: h.triggerWords }) }}</span></div>
        <div class="hook-line">
          <span class="muted small">{{ t('Secret') }}</span>
          <code class="hook-secret">{{ shown[h.id] ? h.secret : '••••••••' }}</code>
          <button class="btn small" @click="shown[h.id] = !shown[h.id]">{{ shown[h.id] ? t('Masquer') : t('Afficher') }}</button>
          <button class="btn small" @click="copy(h.secret)">{{ t('Copier') }}</button>
        </div>
      </template>
      <div class="hook-line">
        <span class="muted small">{{ h.lastAt ? t('Dernier appel {date} : {statut}', { date: formatDateTime(h.lastAt), statut: h.lastStatus }) : t('Jamais utilisé') }}</span>
        <span class="row-actions">
          <button v-if="h.kind === 'out'" class="btn small" @click="test(h)">{{ t('Tester') }}</button>
          <button class="btn small" @click="regenerate(h)">{{ h.kind === 'in' ? t('Nouvelle adresse') : t('Nouveau secret') }}</button>
          <button class="btn small danger" @click="remove(h)">{{ t('Supprimer') }}</button>
        </span>
      </div>
    </li>
  </ul>
</template>
