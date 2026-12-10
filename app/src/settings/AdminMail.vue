<script setup>
// Réglages d'envoi des emails : SMTP, Microsoft 365 (API Graph) ou Gmail (API Gmail).
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';

const s = ref(null);
const form = reactive({});
const secrets = reactive({ smtpPassword: '', graphClientSecret: '', gmailKey: '' });
const testTo = ref('');
const testing = ref(false);
const testResult = ref(null);
const locked = computed(() => s.value?.source === 'env');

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
    toast('Réglages enregistrés', 'info');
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
  <p v-if="!s" class="muted">Chargement…</p>
  <template v-else>
    <p v-if="locked" class="notice">
      L'envoi d'emails est réglé par les variables d'environnement du serveur (<code>MAIL_PROVIDER</code>…) : elles ont la priorité.
      <template v-if="s.error"><br><strong>Erreur dans ces variables : {{ s.error }}</strong></template>
      <template v-else><br>Mode : {{ s.provider }} · expéditeur : {{ s.fromName }} &lt;{{ s.from }}&gt;</template>
    </p>

    <form v-else class="form sso-form" @submit.prevent="save">
      <label class="check"><input v-model="form.enabled" type="checkbox" /> Envoyer des emails</label>
      <p v-if="s.problem" class="form-error">{{ s.problem }}</p>

      <label>Mode d'envoi
        <select v-model="form.provider">
          <option value="smtp">SMTP (tout hébergeur de messagerie)</option>
          <option value="graph">Microsoft 365 (API Graph)</option>
          <option value="gmail">Gmail / Google Workspace (API Gmail)</option>
        </select>
      </label>
      <label>Adresse d'expédition<input v-model="form.from" type="email" placeholder="causerie@mon-entreprise.fr" /></label>
      <label>Nom de l'expéditeur<input v-model="form.fromName" maxlength="80" /></label>
      <label>Adresse du site (pour les liens des emails)
        <input v-model="form.siteUrl" :disabled="s.siteUrlFixed" placeholder="https://chat.mon-entreprise.fr" />
      </label>
      <p v-if="s.siteUrlFixed" class="muted small">Fixée par la variable <code>PUBLIC_URL</code> du serveur.</p>

      <template v-if="form.provider === 'smtp'">
        <label>Serveur SMTP<input v-model="form.smtpHost" placeholder="ssl0.ovh.net, smtp.office365.com, smtp-relay.brevo.com…" /></label>
        <label>Chiffrement
          <select v-model="form.smtpSecurity" @change="onSecurity">
            <option value="starttls">STARTTLS (port 587 en général)</option>
            <option value="tls">TLS dès la connexion (port 465 en général)</option>
            <option value="none">Aucun (relais interne seulement)</option>
          </select>
        </label>
        <label>Port<input v-model="form.smtpPort" type="number" min="1" max="65535" /></label>
        <label>Identifiant<input v-model="form.smtpUsername" autocomplete="off" placeholder="Souvent l'adresse d'expédition" /></label>
        <label>Mot de passe
          <input v-model="secrets.smtpPassword" type="password" autocomplete="new-password"
            :placeholder="s.hasSmtpPassword ? 'Enregistré — laisser vide pour le garder' : ''" />
        </label>
      </template>

      <template v-else-if="form.provider === 'graph'">
        <p class="muted small">
          Dans Microsoft Entra : inscrivez une application, donnez-lui la permission d'<strong>application</strong>
          <code>Mail.Send</code> (Microsoft Graph) avec le consentement administrateur, puis créez un secret.
          L'adresse d'expédition doit être une boîte de votre organisation.
        </p>
        <label>ID du locataire (tenant)<input v-model="form.graphTenant" placeholder="00000000-0000-…" /></label>
        <label>ID de l'application (client)<input v-model="form.graphClientId" /></label>
        <label>Secret
          <input v-model="secrets.graphClientSecret" type="password" autocomplete="new-password"
            :placeholder="s.hasGraphSecret ? 'Enregistré — laisser vide pour le garder' : ''" />
        </label>
      </template>

      <template v-else>
        <p class="muted small">
          Dans Google Cloud : créez un compte de service et téléchargez sa clé JSON. Dans la console d'administration
          Google Workspace, accordez-lui la délégation au niveau du domaine avec le champ d'application
          <code>https://www.googleapis.com/auth/gmail.send</code>. L'adresse d'expédition doit être une boîte du domaine.
        </p>
        <p v-if="s.gmailServiceAccount" class="muted small">Clé enregistrée : <code>{{ s.gmailServiceAccount }}</code></p>
        <label class="btn small file-btn">{{ secrets.gmailKey ? 'Clé chargée ✓' : 'Charger la clé JSON…' }}
          <input type="file" accept=".json,application/json" hidden @change="readKey" />
        </label>
      </template>

      <div class="form-actions"><button class="btn primary">Enregistrer</button></div>
    </form>

    <form class="form inline-form" @submit.prevent="test">
      <h4>Tester</h4>
      <input v-model="testTo" type="email" placeholder="Adresse du destinataire" required />
      <button class="btn" :disabled="testing">{{ testing ? 'Envoi…' : 'Envoyer un email de test' }}</button>
    </form>
    <p v-if="testResult?.ok" class="muted">Email envoyé : vérifiez la boîte de réception (et les indésirables).</p>
    <p v-else-if="testResult" class="form-error">Échec : {{ testResult.error }}</p>
    <p class="muted small">
      Emails envoyés : invitations, mot de passe oublié, confirmation d'adresse et résumé des mentions et messages directs
      non lus pour les personnes absentes (chacun règle le délai dans son profil).
    </p>
  </template>
</template>
