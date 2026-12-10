<script setup>
// Bots (comptes techniques avec jeton d'API) et commandes « / ».
import { computed, onMounted, reactive, ref } from 'vue';
import { api, absolute } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import Avatar from '../components/Avatar.vue';

const bots = ref(null);
const commands = ref(null);
const botForm = reactive({ username: '', displayName: '', roomIds: [] });
const cmdForm = reactive({ name: '', usageHint: '', description: '', url: '', displayName: '' });
const freshToken = ref(null); // { botId, token } : montré une seule fois
const shown = reactive({});

const channels = computed(() =>
  Object.values(state.rooms).filter((r) => r.type !== 'dm').sort((a, b) => a.name.localeCompare(b.name)),
);
const apiBase = absolute('/api').startsWith('http') ? absolute('/api') : location.origin + '/api';

const load = () => attempt(async () => {
  const [b, c] = await Promise.all([api.get('/admin/bots'), api.get('/admin/commands')]);
  bots.value = b.bots;
  commands.value = c.commands;
});
onMounted(load);

async function copy(text) {
  await navigator.clipboard.writeText(text);
  toast('Copié', 'info');
}

async function createBot() {
  await attempt(async () => {
    const r = await api.post('/admin/bots', { ...botForm, roomIds: botForm.roomIds.map(Number) });
    freshToken.value = { botId: r.bot.id, token: r.token };
    Object.assign(botForm, { username: '', displayName: '', roomIds: [] });
    load();
  });
}

async function newToken(b) {
  if (!confirm(`Générer un nouveau jeton pour ${b.displayName} ? L'ancien cessera de fonctionner tout de suite.`)) return;
  await attempt(async () => {
    const r = await api.post(`/admin/bots/${b.id}/token`);
    freshToken.value = { botId: b.id, token: r.token };
    load();
  });
}

async function patchBot(b, data) {
  await attempt(() => api.patch(`/admin/bots/${b.id}`, data));
  load();
}

async function createCommand() {
  const ok = await attempt(async () => {
    await api.post('/admin/commands', cmdForm);
    return true;
  });
  if (ok) {
    Object.assign(cmdForm, { name: '', usageHint: '', description: '', url: '', displayName: '' });
    load();
  }
}

async function patchCommand(c, data) {
  await attempt(() => api.patch(`/admin/commands/${c.id}`, data));
  load();
}

function regenerate(c) {
  if (confirm(`Nouveau secret pour /${c.name} ? L'ancien ne fonctionnera plus.`)) patchCommand(c, { regenerate: true });
}

async function removeCommand(c) {
  if (!confirm(`Supprimer la commande /${c.name} ?`)) return;
  await attempt(() => api.del(`/admin/commands/${c.id}`));
  load();
}
</script>

<template>
  <h4>Bots</h4>
  <form class="form inline-form" @submit.prevent="createBot">
    <input v-model="botForm.username" placeholder="Identifiant (ex. bot-supervision)" required />
    <input v-model="botForm.displayName" placeholder="Nom affiché" maxlength="64" />
    <select v-model="botForm.roomIds" multiple size="3" aria-label="Canaux" title="Canaux rejoints (Ctrl+clic pour plusieurs)">
      <option v-for="r in channels" :key="r.id" :value="r.id">#{{ r.name }}</option>
    </select>
    <button class="btn primary">Créer le bot</button>
  </form>
  <p class="muted small">
    Un bot est un compte sans mot de passe : un programme l'utilise avec son jeton, dans l'en-tête
    <code>Authorization: Bearer cbot_…</code>, sur toute l'API (<code>{{ apiBase }}</code>) et le temps réel
    (<code>/ws</code>). Il lit et écrit dans les canaux dont il est membre ; ajoutez-le comme une personne.
    Ses messages ne déclenchent pas les webhooks sortants (pas de boucle).
  </p>

  <div v-if="freshToken" class="token-box">
    <strong>Jeton du bot — copiez-le maintenant, il ne sera plus affiché :</strong>
    <code class="hook-secret">{{ freshToken.token }}</code>
    <button class="btn small" @click="copy(freshToken.token)">Copier</button>
    <button class="btn small" @click="freshToken = null">J'ai copié le jeton</button>
  </div>

  <p v-if="bots && !bots.length" class="muted">Aucun bot pour l'instant.</p>
  <ul v-else class="hook-list">
    <li v-for="b in bots ?? []" :key="b.id" :class="{ disabled: b.disabled }">
      <div class="hook-head">
        <Avatar :user="b" :size="22" /> <strong>{{ b.displayName }}</strong> <span class="muted">@{{ b.username }}</span>
        <label class="check hook-enabled"><input type="checkbox" :checked="!b.disabled" @change="patchBot(b, { disabled: !$event.target.checked })" /> Actif</label>
      </div>
      <div class="hook-line muted small">
        {{ b.rooms.length ? 'Membre de ' + b.rooms.map((r) => '#' + r).join(', ') : 'Membre d\'aucun canal' }}
        · {{ b.lastUsedAt ? `jeton utilisé le ${formatDateTime(b.lastUsedAt)}` : 'jeton jamais utilisé' }}
      </div>
      <div class="hook-line">
        <span class="row-actions">
          <button class="btn small" @click="newToken(b)">Nouveau jeton</button>
        </span>
      </div>
    </li>
  </ul>

  <h4>Commandes « / »</h4>
  <form class="form inline-form" @submit.prevent="createCommand">
    <input v-model="cmdForm.name" placeholder="Nom (ex. meteo)" maxlength="32" required />
    <input v-model="cmdForm.usageHint" placeholder="Paramètres (ex. <ville>)" maxlength="100" />
    <input v-model="cmdForm.description" placeholder="Description" maxlength="200" />
    <input v-model="cmdForm.url" type="url" placeholder="Adresse du service (https://…)" required />
    <input v-model="cmdForm.displayName" placeholder="Nom sur les réponses (ex. Météo)" maxlength="80" />
    <button class="btn primary">Créer la commande</button>
  </form>
  <p class="muted small">
    Quand quelqu'un tape <code>/meteo Paris</code>, Causerie envoie au service un JSON signé
    (<code>X-Causerie-Signature: sha256=…</code>, HMAC du corps avec le secret) :
    <code>{"command": "/meteo", "text": "Paris", "user": …, "room": …}</code>. Le service répond
    <code>{"text": "…", "visibility": "public"}</code> pour publier dans le canal, ou <code>"private"</code>
    (par défaut) pour que seule la personne voie la réponse.
  </p>
  <p v-if="commands && !commands.length" class="muted">Aucune commande pour l'instant.</p>
  <ul v-else class="hook-list">
    <li v-for="c in commands ?? []" :key="c.id" :class="{ disabled: !c.enabled }">
      <div class="hook-head">
        <strong>/{{ c.name }}</strong> <span class="muted">{{ c.usageHint }} {{ c.description ? '— ' + c.description : '' }}</span>
        <label class="check hook-enabled"><input type="checkbox" :checked="c.enabled" @change="patchCommand(c, { enabled: $event.target.checked })" /> Active</label>
      </div>
      <div class="hook-line"><span class="muted small">Appelle</span> <code>{{ c.url }}</code> <span class="muted small">· répond en « {{ c.displayName }} »</span></div>
      <div class="hook-line">
        <span class="muted small">Secret</span>
        <code class="hook-secret">{{ shown[c.id] ? c.secret : '••••••••' }}</code>
        <button class="btn small" @click="shown[c.id] = !shown[c.id]">{{ shown[c.id] ? 'Masquer' : 'Afficher' }}</button>
        <button class="btn small" @click="copy(c.secret)">Copier</button>
      </div>
      <div class="hook-line">
        <span class="muted small">{{ c.lastAt ? `Dernier appel ${formatDateTime(c.lastAt)} : ${c.lastStatus}` : 'Jamais utilisée' }}</span>
        <span class="row-actions">
          <button class="btn small" @click="regenerate(c)">Nouveau secret</button>
          <button class="btn small danger" @click="removeCommand(c)">Supprimer</button>
        </span>
      </div>
    </li>
  </ul>
</template>
