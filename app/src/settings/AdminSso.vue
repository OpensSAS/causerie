<script setup>
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';

const s = ref(null); // réglages enregistrés
const form = reactive({});
const secret = ref('');
const clearSecret = ref(false);
const testing = ref(false);
const testResult = ref(null);
const locked = computed(() => s.value?.source === 'env');

// Exemples d'adresses selon le fournisseur.
const examples = [
  ['Microsoft 365 / Entra ID', 'https://login.microsoftonline.com/<id-du-tenant>/v2.0'],
  ['Google Workspace', 'https://accounts.google.com'],
  ['Keycloak', 'https://<serveur>/realms/<realm>'],
  ['Authentik', 'https://<serveur>/application/o/<application>'],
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
    toast('Réglages SSO enregistrés', 'info');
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
  toast('Copié', 'info');
}
</script>

<template>
  <p v-if="!s" class="muted">Chargement…</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <p v-if="locked" class="notice">
      Le SSO est réglé par les variables d'environnement <code>OIDC_*</code> du serveur : elles ont la priorité.
      Retirez-les et redémarrez le serveur pour le régler ici.
    </p>

    <div class="sso-callback">
      <span class="muted small">Adresse de retour à déclarer chez le fournisseur</span>
      <template v-if="s.callbackUrl">
        <code>{{ s.callbackUrl }}</code>
        <button type="button" class="btn small" @click="copy(s.callbackUrl)">Copier</button>
      </template>
      <span v-else class="muted small">indisponible : définissez PUBLIC_URL sur le serveur</span>
    </div>

    <fieldset :disabled="locked">
      <label class="check">
        <input v-model="form.enabled" type="checkbox" />
        <span>Activer la connexion SSO<small>Affiche le bouton « Se connecter avec {{ form.name || 'SSO' }} » sur l'écran de connexion.</small></span>
      </label>

      <label>
        Adresse du fournisseur (issuer)
        <span class="sso-row">
          <input v-model="form.issuer" type="url" placeholder="https://login.microsoftonline.com/…/v2.0" />
          <button type="button" class="btn small" :disabled="!form.issuer || testing" @click="test">
            {{ testing ? 'Test…' : 'Tester' }}
          </button>
        </span>
      </label>
      <p v-if="testResult" class="small" :class="testResult.ok ? 'sso-ok' : 'sso-ko'">
        <template v-if="!testResult.ok">Le fournisseur ne répond pas : {{ testResult.error }}</template>
        <template v-else-if="testResult.issuerMatches">Le fournisseur répond correctement.</template>
        <template v-else>
          Le fournisseur répond, mais il s'annonce sous l'adresse <code>{{ testResult.announcedIssuer }}</code> :
          utilisez plutôt celle-ci.
          <button type="button" class="btn small" @click="form.issuer = testResult.announcedIssuer">Utiliser</button>
        </template>
      </p>
      <details class="muted small sso-examples">
        <summary>Exemples d'adresses</summary>
        <ul>
          <li v-for="[name, url] in examples" :key="name">{{ name }} : <code>{{ url }}</code></li>
        </ul>
      </details>

      <label>
        Identifiant client (client ID)
        <input v-model="form.clientId" autocomplete="off" />
      </label>
      <label>
        Secret client
        <input v-model="secret" type="password" autocomplete="new-password"
          :placeholder="s.hasSecret ? 'Enregistré : laissez vide pour le garder' : 'Aucun secret enregistré'" />
      </label>
      <label v-if="s.hasSecret && !secret" class="check">
        <input v-model="clearSecret" type="checkbox" /> <span>Effacer le secret enregistré</span>
      </label>

      <label>
        Texte du bouton
        <input v-model="form.name" maxlength="64" placeholder="Microsoft, Google, Intranet…" />
      </label>
      <label>
        Domaines email autorisés
        <input v-model="form.allowedDomains" placeholder="exemple.fr, filiale.fr (vide : tous)" />
      </label>

      <label class="check">
        <input v-model="form.autoCreate" type="checkbox" />
        <span>Créer le compte à la première connexion<small>Sinon, seuls les comptes déjà créés ici (reliés par leur email) peuvent se connecter.</small></span>
      </label>
      <label class="check">
        <input v-model="form.trustEmail" type="checkbox" />
        <span>Faire confiance à l'email du fournisseur<small>À cocher pour Microsoft Entra ID, qui n'indique pas si l'adresse est vérifiée. Seulement pour un fournisseur de votre organisation.</small></span>
      </label>

      <details class="sso-advanced">
        <summary class="muted small">Avancé</summary>
        <label>
          Portées (scopes)
          <input v-model="form.scopes" placeholder="openid email profile" />
        </label>
      </details>

      <button class="btn primary">Enregistrer</button>
    </fieldset>
  </form>
</template>
