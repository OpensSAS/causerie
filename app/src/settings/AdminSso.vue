<script setup>
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';
import { t } from '../i18n.js';
import AdminSsoSync from './AdminSsoSync.vue';

const s = ref(null); // réglages enregistrés
const form = reactive({});
const secret = ref('');
const clearSecret = ref(false);
const testing = ref(false);
const testResult = ref(null);
const locked = computed(() => s.value?.source === 'env');

// Exemples d'adresses selon le fournisseur.
const examples = [
  ['Microsoft 365 / Entra ID', `https://login.microsoftonline.com/<${t('id-du-tenant')}>/v2.0`],
  ['Google Workspace', 'https://accounts.google.com'],
  ['Keycloak', `https://<${t('serveur')}>/realms/<realm>`],
  ['Authentik', `https://<${t('serveur')}>/application/o/<application>`],
];

async function load() {
  await attempt(async () => {
    s.value = await api.get('/admin/sso');
    Object.assign(form, s.value);
    secret.value = '';
    clearSecret.value = false;
  });
}
onMounted(load);

async function save() {
  const ok = await attempt(async () => {
    await api.put('/admin/sso', {
      enabled: form.enabled,
      issuer: form.issuer,
      clientId: form.clientId,
      clientSecret: secret.value || undefined,
      clearSecret: clearSecret.value,
      name: form.name,
      scopes: form.scopes,
      allowedDomains: form.allowedDomains,
      autoCreate: form.autoCreate,
      trustEmail: form.trustEmail,
    });
    return true;
  });
  if (ok) {
    toast(t('Réglages SSO enregistrés'), 'info');
    load();
  }
}

async function test() {
  testing.value = true;
  testResult.value = null;
  await attempt(async () => {
    testResult.value = await api.post('/admin/sso/test', { issuer: form.issuer });
  });
  testing.value = false;
}

async function copy(text) {
  await navigator.clipboard.writeText(text);
  toast(t('Copié'), 'info');
}
</script>

<template>
  <p v-if="!s" class="muted">{{ t('Chargement…') }}</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <i18n-t v-if="locked" keypath="Le SSO est réglé par les variables d'environnement {v} du serveur : elles ont la priorité. Retirez-les et redémarrez le serveur pour le régler ici." tag="p" scope="global" class="notice">
      <template #v><code>OIDC_*</code></template>
    </i18n-t>

    <div class="sso-callback">
      <span class="muted small">{{ t('Adresse de retour à déclarer chez le fournisseur') }}</span>
      <template v-if="s.callbackUrl">
        <code>{{ s.callbackUrl }}</code>
        <button type="button" class="btn small" @click="copy(s.callbackUrl)">{{ t('Copier') }}</button>
      </template>
      <span v-else class="muted small">{{ t('indisponible : définissez PUBLIC_URL sur le serveur') }}</span>
    </div>

    <fieldset :disabled="locked">
      <label class="check">
        <input v-model="form.enabled" type="checkbox" />
        <span>{{ t('Activer la connexion SSO') }}<small>{{ t("Affiche le bouton « Se connecter avec {nom} » sur l'écran de connexion.", { nom: form.name || 'SSO' }) }}</small></span>
      </label>

      <label>
        {{ t('Adresse du fournisseur (issuer)') }}
        <span class="sso-row">
          <input v-model="form.issuer" type="url" placeholder="https://login.microsoftonline.com/…/v2.0" />
          <button type="button" class="btn small" :disabled="!form.issuer || testing" @click="test">
            {{ testing ? t('Test…') : t('Tester') }}
          </button>
        </span>
      </label>
      <p v-if="testResult" class="small" :class="testResult.ok ? 'sso-ok' : 'sso-ko'">
        <template v-if="!testResult.ok">{{ t('Le fournisseur ne répond pas : {erreur}', { erreur: testResult.error }) }}</template>
        <template v-else-if="testResult.issuerMatches">{{ t('Le fournisseur répond correctement.') }}</template>
        <template v-else>
          <i18n-t keypath="Le fournisseur répond, mais il s'annonce sous l'adresse {adresse} : utilisez plutôt celle-ci." tag="span" scope="global">
            <template #adresse><code>{{ testResult.announcedIssuer }}</code></template>
          </i18n-t>
          <button type="button" class="btn small" @click="form.issuer = testResult.announcedIssuer">{{ t('Utiliser') }}</button>
        </template>
      </p>
      <details class="muted small sso-examples">
        <summary>{{ t("Exemples d'adresses") }}</summary>
        <ul>
          <i18n-t v-for="[name, url] in examples" :key="name" keypath="{nom} : {valeur}" tag="li" scope="global">
            <template #nom>{{ name }}</template>
            <template #valeur><code>{{ url }}</code></template>
          </i18n-t>
        </ul>
      </details>

      <label>
        {{ t('Identifiant client (client ID)') }}
        <input v-model="form.clientId" autocomplete="off" />
      </label>
      <label>
        {{ t('Secret client') }}
        <input v-model="secret" type="password" autocomplete="new-password"
          :placeholder="s.hasSecret ? t('Enregistré : laissez vide pour le garder') : t('Aucun secret enregistré')" />
      </label>
      <label v-if="s.hasSecret && !secret" class="check">
        <input v-model="clearSecret" type="checkbox" /> <span>{{ t('Effacer le secret enregistré') }}</span>
      </label>

      <label>
        {{ t('Texte du bouton') }}
        <input v-model="form.name" maxlength="64" placeholder="Microsoft, Google, Intranet…" />
      </label>
      <label>
        {{ t('Domaines email autorisés') }}
        <input v-model="form.allowedDomains" :placeholder="t('exemple.fr, filiale.fr (vide : tous)')" />
      </label>

      <label class="check">
        <input v-model="form.autoCreate" type="checkbox" />
        <span>{{ t('Créer le compte à la première connexion') }}<small>{{ t('Sinon, seuls les comptes déjà créés ici (reliés par leur email) peuvent se connecter.') }}</small></span>
      </label>
      <label class="check">
        <input v-model="form.trustEmail" type="checkbox" />
        <span>{{ t("Faire confiance à l'email du fournisseur") }}<small>{{ t("À cocher pour Microsoft Entra ID, qui n'indique pas si l'adresse est vérifiée. Seulement pour un fournisseur de votre organisation.") }}</small></span>
      </label>

      <details class="sso-advanced">
        <summary class="muted small">{{ t('Avancé') }}</summary>
        <label>
          {{ t('Portées (scopes)') }}
          <input v-model="form.scopes" placeholder="openid email profile" />
        </label>
      </details>

      <button class="btn primary">{{ t('Enregistrer') }}</button>
    </fieldset>
  </form>
  <AdminSsoSync v-if="s" :key="`${s.enabled}-${s.issuer}-${s.scopes}`" />
</template>
