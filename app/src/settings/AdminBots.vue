<script setup>
// Bots (comptes techniques avec jeton d'API) et commandes « / ».
import { computed, onMounted, reactive, ref } from 'vue';
import { api, absolute } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';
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
  toast(t('Copié'), 'info');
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
  if (!confirm(t("Générer un nouveau jeton pour {nom} ? L'ancien cessera de fonctionner tout de suite.", { nom: b.displayName }))) return;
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
  if (confirm(t("Nouveau secret pour /{nom} ? L'ancien ne fonctionnera plus.", { nom: c.name }))) patchCommand(c, { regenerate: true });
}

async function removeCommand(c) {
  if (!confirm(t('Supprimer la commande /{nom} ?', { nom: c.name }))) return;
  await attempt(() => api.del(`/admin/commands/${c.id}`));
  load();
}
</script>

<template>
  <h4>{{ t('Bots') }}</h4>
  <form class="form inline-form" @submit.prevent="createBot">
    <input v-model="botForm.username" :placeholder="t('Identifiant (ex. bot-supervision)')" required />
    <input v-model="botForm.displayName" :placeholder="t('Nom affiché')" maxlength="64" />
    <select v-model="botForm.roomIds" multiple size="3" :aria-label="t('Canaux')" :title="t('Canaux rejoints (Ctrl+clic pour plusieurs)')">
      <option v-for="r in channels" :key="r.id" :value="r.id">#{{ r.name }}</option>
    </select>
    <button class="btn primary">{{ t('Créer le bot') }}</button>
  </form>
  <i18n-t keypath="Un bot est un compte sans mot de passe : un programme l'utilise avec son jeton, dans l'en-tête {entete}, sur toute l'API ({api}) et le temps réel ({ws}). Il lit et écrit dans les canaux dont il est membre ; ajoutez-le comme une personne. Ses messages ne déclenchent pas les webhooks sortants (pas de boucle)." tag="p" class="muted small" scope="global">
    <template #entete><code>Authorization: Bearer cbot_…</code></template>
    <template #api><code>{{ apiBase }}</code></template>
    <template #ws><code>/ws</code></template>
  </i18n-t>

  <div v-if="freshToken" class="token-box">
    <strong>{{ t('Jeton du bot — copiez-le maintenant, il ne sera plus affiché :') }}</strong>
    <code class="hook-secret">{{ freshToken.token }}</code>
    <button class="btn small" @click="copy(freshToken.token)">{{ t('Copier') }}</button>
    <button class="btn small" @click="freshToken = null">{{ t("J'ai copié le jeton") }}</button>
  </div>

  <p v-if="bots && !bots.length" class="muted">{{ t("Aucun bot pour l'instant.") }}</p>
  <ul v-else class="hook-list">
    <li v-for="b in bots ?? []" :key="b.id" :class="{ disabled: b.disabled }">
      <div class="hook-head">
        <Avatar :user="b" :size="22" /> <strong>{{ b.displayName }}</strong> <span class="muted">@{{ b.username }}</span>
        <label class="check hook-enabled"><input type="checkbox" :checked="!b.disabled" @change="patchBot(b, { disabled: !$event.target.checked })" /> {{ t('Actif') }}</label>
      </div>
      <div class="hook-line muted small">
        {{ b.rooms.length ? t('Membre de {canaux}', { canaux: b.rooms.map((r) => '#' + r).join(', ') }) : t('Membre d\'aucun canal') }}
        · {{ b.lastUsedAt ? t('jeton utilisé le {date}', { date: formatDateTime(b.lastUsedAt) }) : t('jeton jamais utilisé') }}
      </div>
      <div class="hook-line">
        <span class="row-actions">
          <button class="btn small" @click="newToken(b)">{{ t('Nouveau jeton') }}</button>
        </span>
      </div>
    </li>
  </ul>

  <h4>{{ t('Commandes « / »') }}</h4>
  <form class="form inline-form" @submit.prevent="createCommand">
    <input v-model="cmdForm.name" :placeholder="t('Nom (ex. meteo)')" maxlength="32" required />
    <input v-model="cmdForm.usageHint" :placeholder="t('Paramètres (ex. {ex})', { ex: `<${t('ville')}>` })" maxlength="100" />
    <input v-model="cmdForm.description" :placeholder="t('Description')" maxlength="200" />
    <input v-model="cmdForm.url" type="url" :placeholder="t('Adresse du service (https://…)')" required />
    <input v-model="cmdForm.displayName" :placeholder="t('Nom sur les réponses (ex. Météo)')" maxlength="80" />
    <button class="btn primary">{{ t('Créer la commande') }}</button>
  </form>
  <i18n-t keypath="Quand quelqu'un tape {commande}, Causerie envoie au service un JSON signé ({entete}, HMAC du corps avec le secret) : {corps}. Le service répond {reponse} pour publier dans le canal, ou {prive} (par défaut) pour que seule la personne voie la réponse." tag="p" class="muted small" scope="global">
    <template #commande><code>/meteo Paris</code></template>
    <template #entete><code>X-Causerie-Signature: sha256=…</code></template>
    <template #corps><code>{"command": "/meteo", "text": "Paris", "user": …, "room": …}</code></template>
    <template #reponse><code>{"text": "…", "visibility": "public"}</code></template>
    <template #prive><code>"private"</code></template>
  </i18n-t>
  <p v-if="commands && !commands.length" class="muted">{{ t("Aucune commande pour l'instant.") }}</p>
  <ul v-else class="hook-list">
    <li v-for="c in commands ?? []" :key="c.id" :class="{ disabled: !c.enabled }">
      <div class="hook-head">
        <strong>/{{ c.name }}</strong> <span class="muted">{{ c.usageHint }} {{ c.description ? '— ' + c.description : '' }}</span>
        <label class="check hook-enabled"><input type="checkbox" :checked="c.enabled" @change="patchCommand(c, { enabled: $event.target.checked })" /> {{ t('Active') }}</label>
      </div>
      <div class="hook-line"><span class="muted small">{{ t('Appelle') }}</span> <code>{{ c.url }}</code> <span class="muted small">· {{ t('répond en « {nom} »', { nom: c.displayName }) }}</span></div>
      <div class="hook-line">
        <span class="muted small">{{ t('Secret') }}</span>
        <code class="hook-secret">{{ shown[c.id] ? c.secret : '••••••••' }}</code>
        <button class="btn small" @click="shown[c.id] = !shown[c.id]">{{ shown[c.id] ? t('Masquer') : t('Afficher') }}</button>
        <button class="btn small" @click="copy(c.secret)">{{ t('Copier') }}</button>
      </div>
      <div class="hook-line">
        <span class="muted small">{{ c.lastAt ? t('Dernier appel {date} : {statut}', { date: formatDateTime(c.lastAt), statut: c.lastStatus }) : t('Jamais utilisée') }}</span>
        <span class="row-actions">
          <button class="btn small" @click="regenerate(c)">{{ t('Nouveau secret') }}</button>
          <button class="btn small danger" @click="removeCommand(c)">{{ t('Supprimer') }}</button>
        </span>
      </div>
    </li>
  </ul>
</template>
