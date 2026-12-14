<script setup>
// Réglages d'envoi des emails : SMTP, Microsoft 365 (API Graph) ou Gmail (API Gmail).
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { t } from '../i18n.js';

const s = ref(null);
const form = reactive({});
const secrets = reactive({ smtpPassword: '', graphClientSecret: '', gmailKey: '' });
const testTo = ref('');
const testing = ref(false);
const testResult = ref(null);
const locked = computed(() => s.value?.source === 'env');
// Résumé des réglages fixés par les variables d'environnement.
const envSummary = computed(() => t('Mode : {mode} · expéditeur : {nom} <{adresse}>',
  { mode: s.value?.provider, nom: s.value?.fromName, adresse: s.value?.from }));

async function load() {
  await attempt(async () => {
    s.value = await api.get('/admin/mail');
    Object.assign(form, s.value);
    Object.assign(secrets, { smtpPassword: '', graphClientSecret: '', gmailKey: '' });
  });
}
onMounted(() => {
  testTo.value = state.me.email ?? '';
  load();
});

// Ports usuels selon le chiffrement choisi.
function onSecurity() {
  form.smtpPort = { starttls: 587, tls: 465, none: 25 }[form.smtpSecurity] ?? form.smtpPort;
}

async function readKey(e) {
  const file = e.target.files?.[0];
  e.target.value = '';
  if (file) secrets.gmailKey = await file.text();
}

async function save() {
  const ok = await attempt(async () => {
    await api.put('/admin/mail', {
      enabled: form.enabled, provider: form.provider, from: form.from, fromName: form.fromName, siteUrl: form.siteUrl,
      smtpHost: form.smtpHost, smtpPort: Number(form.smtpPort), smtpSecurity: form.smtpSecurity, smtpUsername: form.smtpUsername,
      smtpPassword: secrets.smtpPassword, graphTenant: form.graphTenant, graphClientId: form.graphClientId,
      graphClientSecret: secrets.graphClientSecret, gmailKey: secrets.gmailKey,
    });
    return true;
  });
  if (ok) {
    toast(t('Réglages enregistrés'), 'info');
    load();
  }
}

async function test() {
  testing.value = true;
  testResult.value = null;
  await attempt(async () => (testResult.value = await api.post('/admin/mail/test', { to: testTo.value })));
  testing.value = false;
}
</script>

<template>
  <p v-if="!s" class="muted">{{ t('Chargement…') }}</p>
  <template v-else>
    <p v-if="locked" class="notice">
      <i18n-t keypath="L'envoi d'emails est réglé par les variables d'environnement du serveur ({v}…) : elles ont la priorité." tag="span" scope="global">
        <template #v><code>MAIL_PROVIDER</code></template>
      </i18n-t>
      <template v-if="s.error"><br><strong>{{ t('Erreur dans ces variables : {erreur}', { erreur: s.error }) }}</strong></template>
      <template v-else><br>{{ envSummary }}</template>
    </p>

    <form v-else class="form sso-form" @submit.prevent="save">
      <label class="check"><input v-model="form.enabled" type="checkbox" /> {{ t('Envoyer des emails') }}</label>
      <p v-if="s.problem" class="form-error">{{ s.problem }}</p>

      <label>{{ t("Mode d'envoi") }}
        <select v-model="form.provider">
          <option value="smtp">{{ t('SMTP (tout hébergeur de messagerie)') }}</option>
          <option value="graph">{{ t('Microsoft 365 (API Graph)') }}</option>
          <option value="gmail">{{ t('Gmail / Google Workspace (API Gmail)') }}</option>
        </select>
      </label>
      <label>{{ t("Adresse d'expédition") }}<input v-model="form.from" type="email" placeholder="causerie@mon-entreprise.fr" /></label>
      <label>{{ t("Nom de l'expéditeur") }}<input v-model="form.fromName" maxlength="80" /></label>
      <label>{{ t('Adresse du site (pour les liens des emails)') }}
        <input v-model="form.siteUrl" :disabled="s.siteUrlFixed" placeholder="https://chat.mon-entreprise.fr" />
      </label>
      <i18n-t v-if="s.siteUrlFixed" keypath="Fixée par la variable {v} du serveur." tag="p" scope="global" class="muted small">
        <template #v><code>PUBLIC_URL</code></template>
      </i18n-t>

      <template v-if="form.provider === 'smtp'">
        <label>{{ t('Serveur SMTP') }}<input v-model="form.smtpHost" placeholder="ssl0.ovh.net, smtp.office365.com, smtp-relay.brevo.com…" /></label>
        <label>{{ t('Chiffrement') }}
          <select v-model="form.smtpSecurity" @change="onSecurity">
            <option value="starttls">{{ t('STARTTLS (port 587 en général)') }}</option>
            <option value="tls">{{ t('TLS dès la connexion (port 465 en général)') }}</option>
            <option value="none">{{ t('Aucun (relais interne seulement)') }}</option>
          </select>
        </label>
        <label>{{ t('Port') }}<input v-model="form.smtpPort" type="number" min="1" max="65535" /></label>
        <label>{{ t('Identifiant') }}<input v-model="form.smtpUsername" autocomplete="off" :placeholder="t('Souvent l\'adresse d\'expédition')" /></label>
        <label>{{ t('Mot de passe') }}
          <input v-model="secrets.smtpPassword" type="password" autocomplete="new-password"
            :placeholder="s.hasSmtpPassword ? t('Enregistré — laisser vide pour le garder') : ''" />
        </label>
      </template>

      <template v-else-if="form.provider === 'graph'">
        <i18n-t keypath="Dans Microsoft Entra : inscrivez une application, donnez-lui la permission d'{type} {permission} (Microsoft Graph) avec le consentement administrateur, puis créez un secret. L'adresse d'expédition doit être une boîte de votre organisation." tag="p" scope="global" class="muted small">
          <template #type><strong>{{ t('application') }}</strong></template>
          <template #permission><code>Mail.Send</code></template>
        </i18n-t>
        <label>{{ t('ID du locataire (tenant)') }}<input v-model="form.graphTenant" placeholder="00000000-0000-…" /></label>
        <label>{{ t("ID de l'application (client)") }}<input v-model="form.graphClientId" /></label>
        <label>{{ t('Secret') }}
          <input v-model="secrets.graphClientSecret" type="password" autocomplete="new-password"
            :placeholder="s.hasGraphSecret ? t('Enregistré — laisser vide pour le garder') : ''" />
        </label>
      </template>

      <template v-else>
        <i18n-t keypath="Dans Google Cloud : créez un compte de service et téléchargez sa clé JSON. Dans la console d'administration Google Workspace, accordez-lui la délégation au niveau du domaine avec le champ d'application {portee}. L'adresse d'expédition doit être une boîte du domaine." tag="p" scope="global" class="muted small">
          <template #portee><code>https://www.googleapis.com/auth/gmail.send</code></template>
        </i18n-t>
        <i18n-t v-if="s.gmailServiceAccount" keypath="Clé enregistrée : {compte}" tag="p" scope="global" class="muted small">
          <template #compte><code>{{ s.gmailServiceAccount }}</code></template>
        </i18n-t>
        <label class="btn small file-btn">{{ secrets.gmailKey ? t('Clé chargée ✓') : t('Charger la clé JSON…') }}
          <input type="file" accept=".json,application/json" hidden @change="readKey" />
        </label>
      </template>

      <div class="form-actions"><button class="btn primary">{{ t('Enregistrer') }}</button></div>
    </form>

    <form class="form inline-form" @submit.prevent="test">
      <h4>{{ t('Tester') }}</h4>
      <input v-model="testTo" type="email" :placeholder="t('Adresse du destinataire')" required />
      <button class="btn" :disabled="testing">{{ testing ? t('Envoi…') : t('Envoyer un email de test') }}</button>
    </form>
    <p v-if="testResult?.ok" class="muted">{{ t('Email envoyé : vérifiez la boîte de réception (et les indésirables).') }}</p>
    <p v-else-if="testResult" class="form-error">{{ t('Échec : {erreur}', { erreur: testResult.error }) }}</p>
    <p class="muted small">
      {{ t("Emails envoyés : invitations, mot de passe oublié, confirmation d'adresse et résumé des mentions et messages directs non lus pour les personnes absentes (chacun règle le délai dans son profil).") }}
    </p>
  </template>
</template>
