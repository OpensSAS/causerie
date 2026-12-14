<script setup>
/** Journal d'audit : actions d'administration et de sécurité, les plus récentes d'abord. */
import { onMounted, ref, watch } from 'vue';
import { api } from '../api.js';
import { attempt } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

const entries = ref(null);
const hasMore = ref(false);
const kind = ref('');
const q = ref('');
const KINDS = [['', t('Tout')], ['auth.', t('Connexions')], ['2fa.', t('Double authentification')], ['POST ', t('Créations')],
  ['PATCH ', t('Modifications')], ['PUT ', t('Réglages')], ['DELETE ', t('Suppressions')], ['retention.', t('Rétention')]];

// Libellés lisibles des actions enregistrées automatiquement (« PATCH users/12 »).
const AREAS = {
  users: t('compte'), roles: t('rôle'), groups: t('équipe'), 'groups-settings': t('réglages des équipes'), invites: t('invitation'),
  webhooks: 'webhook', bots: 'bot', commands: t('commande'), sso: 'SSO', mail: t('emails'), branding: t('personnalisation'),
  backups: t('sauvegarde'), emojis: 'emoji', retention: t('rétention'), calls: t('visio'), import: t('import'),
};
const VERBS = { POST: t('Création'), PUT: t('Réglage'), PATCH: t('Modification'), DELETE: t('Suppression') };
const SPECIAL = {
  'auth.login': t('Connexion'), 'auth.login_failed': t('Mot de passe erroné'), '2fa.enabled': t('Double authentification activée'),
  '2fa.disabled': t('Double authentification désactivée'), '2fa.failed': t('Code de double authentification erroné'),
  '2fa.recovery_used': t('Code de secours utilisé'), '2fa.recovery_renewed': t('Nouveaux codes de secours'),
  'retention.purge': t('Purge des anciens messages'),
};
function label(e) {
  if (SPECIAL[e.action]) return SPECIAL[e.action];
  const [verb, path = ''] = e.action.split(' ');
  const parts = path.split('/');
  const area = AREAS[parts[0]] ?? parts[0];
  const rest = parts.slice(1).join('/');
  return t('{verbe} : {objet}', { verbe: VERBS[verb] ?? verb, objet: `${area}${rest ? ` (${rest})` : ''}` });
}
function details(e) {
  if (e.action === 'retention.purge' && e.details) return t('{messages} message(s), {fichiers} fichier(s)', { messages: e.details.messages, fichiers: e.details.files });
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
    <select v-model="kind" :aria-label="t('Type d\'action')">
      <option v-for="[v, l] in KINDS" :key="v" :value="v">{{ l }}</option>
    </select>
    <input v-model="q" type="search" :placeholder="t('Chercher une personne')" :aria-label="t('Chercher une personne')" />
  </div>
  <p v-if="!entries" class="muted">{{ t('Chargement…') }}</p>
  <p v-else-if="!entries.length" class="muted">{{ t('Rien dans le journal pour ce filtre.') }}</p>
  <table v-else class="admin-table audit-table">
    <thead><tr><th>{{ t('Date') }}</th><th>{{ t('Qui') }}</th><th>{{ t('Action') }}</th></tr></thead>
    <tbody>
      <tr v-for="e in entries" :key="e.id">
        <td class="nowrap">{{ formatDateTime(e.at) }}</td>
        <td>{{ e.user ? `${e.user.displayName} (@${e.user.username})` : 'Causerie' }}</td>
        <td>{{ label(e) }} <small v-if="details(e)" class="muted">· {{ details(e) }}</small></td>
      </tr>
    </tbody>
  </table>
  <button v-if="hasMore" class="btn" @click="load(true)">{{ t('Plus ancien') }}</button>
</template>
