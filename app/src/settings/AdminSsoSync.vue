<script setup>
/** Synchronisation des équipes avec le fournisseur d'identité : périodique, ou lancée à la main. */
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

const s = ref(null);
const form = reactive({ method: 'auto', intervalMinutes: 0 });
let timer = null;

const METHODS = computed(() => ({
  keycloak: 'Keycloak',
  casdoor: 'Casdoor',
  refresh: t('jeton de renouvellement'),
}));
const INTERVALS = [0, 15, 60, 360, 1440];
const intervalLabel = (m) => (m === 0 ? t('Jamais (seulement à la main)')
  : m < 60 ? t('Toutes les {n} minutes', { n: m })
  : m === 60 ? t('Toutes les heures')
  : m < 1440 ? t('Toutes les {n} heures', { n: m / 60 })
  : t('Une fois par jour'));
const effective = computed(() => (form.method === 'auto' ? s.value?.detected : form.method));

function apply(r, keepForm = false) {
  const was = s.value?.running;
  s.value = r;
  if (!keepForm) Object.assign(form, { method: r.method, intervalMinutes: r.intervalMinutes });
  clearTimeout(timer);
  if (r.running) timer = setTimeout(refresh, 1200);
  else if (was) toast(r.report?.error ? t('Synchronisation en échec : {erreur}', { erreur: r.report.error }) : summary(r.report), r.report?.error ? undefined : 'info');
}
async function refresh() {
  const r = await api.get('/admin/sso/sync').catch(() => null);
  if (r) apply(r, true);
}
onMounted(() => attempt(async () => apply(await api.get('/admin/sso/sync'))));
onBeforeUnmount(() => clearTimeout(timer));

async function save() {
  const ok = await attempt(async () => {
    apply(await api.put('/admin/sso/sync', { ...form }));
    return true;
  });
  if (ok) toast(form.intervalMinutes ? t('Synchronisation périodique enregistrée') : t('Enregistré : synchronisation seulement à la main'), 'info');
}
async function runNow() {
  await attempt(async () => apply(await api.post('/admin/sso/sync'), true));
}
function summary(r) {
  return t('{n} compte(s) : {modifies} modifié(s), {inchanges} inchangé(s), {ignores} non synchronisé(s)', { n: r.total, modifies: r.changed, inchanges: r.unchanged, ignores: r.skipped });
}
</script>

<template>
  <template v-if="s?.configured">
    <h4>{{ t('Synchronisation des équipes') }}</h4>
    <p class="muted small">{{ t("Les équipes reliées à un groupe du fournisseur sont mises à jour à chaque connexion SSO. Ici, Causerie va en plus relire les groupes de tout le monde chez le fournisseur, sans attendre que chacun se reconnecte : à intervalle régulier, ou tout de suite avec le bouton.") }}</p>
    <form class="form sso-form" @submit.prevent="save">
      <label>{{ t('Méthode') }}
        <select v-model="form.method">
          <option value="auto">{{ s.detected ? t('Automatique (détecté : {methode})', { methode: METHODS[s.detected] }) : t('Automatique') }}</option>
          <option value="keycloak">{{ t('Keycloak (API d\'administration)') }}</option>
          <option value="casdoor">{{ t('Casdoor (API)') }}</option>
          <option value="refresh">{{ t('Tout fournisseur (jeton de renouvellement)') }}</option>
        </select>
      </label>
      <i18n-t v-if="effective === 'keycloak'" keypath="À faire une fois dans Keycloak, sur le client utilisé par Causerie : onglet Settings, cochez {compte} ; puis onglet {onglet} → Assign role → client {client} → rôle {role}. Sur les versions récentes, ajoutez le même rôle dans Client scopes → {dedie} → Scope." tag="p" class="muted small" scope="global">
        <template #compte><strong>Service accounts roles</strong></template>
        <template #onglet><strong>Service account roles</strong></template>
        <template #client><code>realm-management</code></template>
        <template #role><code>view-users</code></template>
        <template #dedie><code>{{ t('client') }}-dedicated</code></template>
      </i18n-t>
      <p v-else-if="effective === 'casdoor'" class="muted small">{{ t("Rien à régler dans Casdoor : l'identifiant et le secret de l'application suffisent pour lire les comptes de son organisation.") }}</p>
      <template v-else-if="effective === 'refresh'">
        <i18n-t keypath="Causerie garde le jeton de renouvellement reçu à la connexion de chacun et s'en sert pour redemander ses groupes. Seules les personnes qui se sont connectées par le SSO depuis l'activation sont couvertes ({n} sur {total} pour l'instant)." tag="p" class="muted small" scope="global">
          <template #n>{{ s.withToken }}</template>
          <template #total>{{ s.linked }}</template>
        </i18n-t>
        <i18n-t v-if="!s.hasOfflineAccess" keypath="{attention} : ajoutez {portee} aux portées (ci-dessus, « Avancé »), sinon la plupart des fournisseurs ne donnent pas de jeton durable." tag="p" class="notice warn" scope="global">
          <template #attention><strong>{{ t('Attention') }}</strong></template>
          <template #portee><code>offline_access</code></template>
        </i18n-t>
      </template>
      <label>{{ t('Fréquence') }}
        <select v-model.number="form.intervalMinutes">
          <option v-for="m in INTERVALS" :key="m" :value="m">{{ intervalLabel(m) }}</option>
          <option v-if="!INTERVALS.includes(form.intervalMinutes)" :value="form.intervalMinutes">{{ t('Toutes les {n} minutes', { n: form.intervalMinutes }) }}</option>
        </select>
      </label>
      <div class="form-actions">
        <button class="btn primary">{{ t('Enregistrer') }}</button>
        <button type="button" class="btn" :disabled="s.running" @click="runNow">{{ s.running ? t('Synchronisation en cours…') : t('Synchroniser tout le monde maintenant') }}</button>
      </div>
    </form>
    <p v-if="s.running" class="job-status"><strong>{{ t('Synchronisation') }}</strong> : {{ s.progress }}…</p>
    <div v-else-if="s.report" class="notice" :class="s.report.error ? 'warn' : 'ok'">
      <p><strong>{{ t('Dernière synchronisation') }}</strong>
        ({{ formatDateTime(s.report.at) }}, {{ s.report.trigger === 'manuel' ? t('lancée à la main') : t('périodique') }}<template v-if="s.report.method">, {{ METHODS[s.report.method] }}</template>)</p>
      <p v-if="s.report.error">{{ s.report.error }}</p>
      <template v-else>
        <p>{{ summary(s.report) }}</p>
        <p v-for="n in s.report.notes" :key="n" class="small">{{ t('Méthode de secours utilisée : {raison}', { raison: n }) }}</p>
        <details v-if="s.report.details.length">
          <summary>{{ t('Détail') }}</summary>
          <ul>
            <li v-for="d in s.report.details" :key="d.username">
              <strong>@{{ d.username }}</strong> :
              <template v-if="d.status === 'changed'">{{ t('{avant} → {apres}', { avant: d.before.join(', ') || t('aucune équipe'), apres: d.after.join(', ') || t('aucune équipe') }) }}</template>
              <template v-else>{{ t('non synchronisé — {raison}', { raison: d.reason }) }}</template>
            </li>
          </ul>
        </details>
      </template>
    </div>
  </template>
</template>
