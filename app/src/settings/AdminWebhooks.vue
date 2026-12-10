<script setup>
import { computed, onMounted, reactive, ref } from 'vue';
import { api, absolute } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';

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
  if (!confirm(`Supprimer le webhook « ${h.name} » ? Les messages déjà publiés restent.`)) return;
  await attempt(() => api.del(`/admin/webhooks/${h.id}`));
  load();
}

async function regenerate(h) {
  const what = h.kind === 'in' ? "l'adresse" : 'le secret';
  if (!confirm(`Générer ${what} à nouveau ? L'ancien ne fonctionnera plus.`)) return;
  if (await patch(h, { regenerate: true })) shown[h.id] = true;
}

async function test(h) {
  await attempt(async () => {
    const { status } = await api.post(`/admin/webhooks/${h.id}/test`);
    toast(`Réponse de l'outil : ${status}`, status.startsWith('2') ? 'info' : undefined);
    load();
  });
}

async function copy(text) {
  await navigator.clipboard.writeText(text);
  toast('Copié', 'info');
}

const fullUrl = (h) => absolute(h.path);
</script>

<template>
  <form class="form inline-form" @submit.prevent="create">
    <h4>Nouveau webhook</h4>
    <select v-model="form.kind" aria-label="Type">
      <option value="in">Entrant : un outil publie dans un canal</option>
      <option value="out">Sortant : prévenir un outil à chaque message</option>
    </select>
    <select v-model="form.roomId" required aria-label="Canal">
      <option value="" disabled>Canal…</option>
      <option v-for="r in channels" :key="r.id" :value="r.id">#{{ r.name }}</option>
    </select>
    <input v-model="form.name" placeholder="Nom affiché (ex. Supervision)" maxlength="80" required />
    <template v-if="form.kind === 'out'">
      <input v-model="form.url" type="url" placeholder="Adresse de l'outil (https://…)" required />
      <input v-model="form.triggerWords" placeholder="Mots déclencheurs (facultatif, ex. !meteo, !aide)" />
    </template>
    <button class="btn primary">Créer</button>
  </form>
  <p class="muted small">
    <strong>Entrant</strong> : l'outil envoie <code>POST</code> à l'adresse donnée, avec <code>{"text": "…"}</code>
    (champs facultatifs : <code>username</code>, <code>parentId</code> pour répondre dans un fil).
    <strong>Sortant</strong> : chaque message du canal est envoyé en JSON, signé par l'en-tête
    <code>X-Causerie-Signature: sha256=…</code> (HMAC du corps avec le secret). Si l'outil répond
    <code>{"text": "…"}</code>, la réponse est publiée dans le canal ou le fil.
  </p>

  <p v-if="hooks && !hooks.length" class="muted">Aucun webhook pour l'instant.</p>
  <ul v-else class="hook-list">
    <li v-for="h in hooks ?? []" :key="h.id" :class="{ disabled: !h.enabled }">
      <div class="hook-head">
        <span class="room-badge">{{ h.kind === 'in' ? 'Entrant' : 'Sortant' }}</span>
        <strong>{{ h.name }}</strong> <span class="muted">dans #{{ h.roomName }}</span>
        <label class="check hook-enabled"><input type="checkbox" :checked="h.enabled" @change="patch(h, { enabled: $event.target.checked })" /> Actif</label>
      </div>
      <div v-if="h.kind === 'in'" class="hook-line">
        <span class="muted small">Adresse</span>
        <code class="hook-secret">{{ shown[h.id] ? fullUrl(h) : fullUrl(h).replace(/[^/]+$/, '••••••••') }}</code>
        <button class="btn small" @click="shown[h.id] = !shown[h.id]">{{ shown[h.id] ? 'Masquer' : 'Afficher' }}</button>
        <button class="btn small" @click="copy(fullUrl(h))">Copier</button>
      </div>
      <template v-else>
        <div class="hook-line"><span class="muted small">Envoie à</span> <code>{{ h.url }}</code>
          <span v-if="h.triggerWords" class="muted small">· seulement si le message commence par {{ h.triggerWords }}</span></div>
        <div class="hook-line">
          <span class="muted small">Secret</span>
          <code class="hook-secret">{{ shown[h.id] ? h.secret : '••••••••' }}</code>
          <button class="btn small" @click="shown[h.id] = !shown[h.id]">{{ shown[h.id] ? 'Masquer' : 'Afficher' }}</button>
          <button class="btn small" @click="copy(h.secret)">Copier</button>
        </div>
      </template>
      <div class="hook-line">
        <span class="muted small">{{ h.lastAt ? `Dernier appel ${formatDateTime(h.lastAt)} : ${h.lastStatus}` : 'Jamais utilisé' }}</span>
        <span class="row-actions">
          <button v-if="h.kind === 'out'" class="btn small" @click="test(h)">Tester</button>
          <button class="btn small" @click="regenerate(h)">{{ h.kind === 'in' ? 'Nouvelle adresse' : 'Nouveau secret' }}</button>
          <button class="btn small danger" @click="remove(h)">Supprimer</button>
        </span>
      </div>
    </li>
  </ul>
</template>
