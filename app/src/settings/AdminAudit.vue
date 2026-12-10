<script setup>
/** Journal d'audit : actions d'administration et de sécurité, les plus récentes d'abord. */
import { onMounted, ref, watch } from 'vue';
import { api } from '../api.js';
import { attempt } from '../store.js';
import { formatDateTime } from '../format.js';

const entries = ref(null);
const hasMore = ref(false);
const kind = ref('');
const q = ref('');
const KINDS = [['', 'Tout'], ['auth.', 'Connexions'], ['2fa.', 'Double authentification'], ['POST ', 'Créations'],
  ['PATCH ', 'Modifications'], ['PUT ', 'Réglages'], ['DELETE ', 'Suppressions'], ['retention.', 'Rétention']];

// Libellés lisibles des actions enregistrées automatiquement (« PATCH users/12 »).
const AREAS = {
  users: 'compte', roles: 'rôle', groups: 'groupe', 'groups-settings': 'réglages des groupes', invites: 'invitation',
  webhooks: 'webhook', bots: 'bot', commands: 'commande', sso: 'SSO', mail: 'emails', branding: 'personnalisation',
  backups: 'sauvegarde', emojis: 'emoji', retention: 'rétention', calls: 'visio', import: 'import',
};
const VERBS = { POST: 'Création', PUT: 'Réglage', PATCH: 'Modification', DELETE: 'Suppression' };
const SPECIAL = {
  'auth.login': 'Connexion', 'auth.login_failed': 'Mot de passe erroné', '2fa.enabled': 'Double authentification activée',
  '2fa.disabled': 'Double authentification désactivée', '2fa.failed': 'Code de double authentification erroné',
  '2fa.recovery_used': 'Code de secours utilisé', '2fa.recovery_renewed': 'Nouveaux codes de secours',
  'retention.purge': 'Purge des anciens messages',
};
function label(e) {
  if (SPECIAL[e.action]) return SPECIAL[e.action];
  const [verb, path = ''] = e.action.split(' ');
  const parts = path.split('/');
  const area = AREAS[parts[0]] ?? parts[0];
  const rest = parts.slice(1).join('/');
  return `${VERBS[verb] ?? verb} : ${area}${rest ? ` (${rest})` : ''}`;
}
function details(e) {
  if (e.action === 'retention.purge' && e.details) return `${e.details.messages} message(s), ${e.details.files} fichier(s)`;
  return '';
}

async function load(more = false) {
  const before = more ? entries.value.at(-1)?.id : undefined;
  const params = new URLSearchParams({ action: kind.value, q: q.value, ...(before ? { before } : {}) });
  await attempt(async () => {
    const r = await api.get(`/admin/audit?${params}`);
    entries.value = more ? [...entries.value, ...r.entries] : r.entries;
    hasMore.value = r.hasMore;
  });
}
onMounted(() => load());
let timer;
watch([kind, q], () => {
  clearTimeout(timer);
  timer = setTimeout(() => load(), 250);
});
</script>

<template>
  <div class="inline-form">
    <select v-model="kind" aria-label="Type d'action">
      <option v-for="[v, l] in KINDS" :key="v" :value="v">{{ l }}</option>
    </select>
    <input v-model="q" type="search" placeholder="Chercher une personne" aria-label="Chercher une personne" />
  </div>
  <p v-if="!entries" class="muted">Chargement…</p>
  <p v-else-if="!entries.length" class="muted">Rien dans le journal pour ce filtre.</p>
  <table v-else class="admin-table audit-table">
    <thead><tr><th>Date</th><th>Qui</th><th>Action</th></tr></thead>
    <tbody>
      <tr v-for="e in entries" :key="e.id">
        <td class="nowrap">{{ formatDateTime(e.at) }}</td>
        <td>{{ e.user ? `${e.user.displayName} (@${e.user.username})` : 'Causerie' }}</td>
        <td>{{ label(e) }} <small v-if="details(e)" class="muted">· {{ details(e) }}</small></td>
      </tr>
    </tbody>
  </table>
  <button v-if="hasMore" class="btn" @click="load(true)">Plus ancien</button>
</template>
