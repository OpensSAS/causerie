<script setup>
import { onMounted, reactive, ref } from 'vue';
import { notificationPermission, requestNotificationPermission, autostartEnabled, setAutostart } from '../native.js';
import { api, serverUrl, absolute, isApp } from '../api.js';
import { state, attempt, toast, setStatus, setPrefs, uploadAvatar, removeAvatar, ssoSyncText } from '../store.js';
import Icon from '../components/Icon.vue';
import Avatar from '../components/Avatar.vue';
import StatusEditor from '../components/StatusEditor.vue';
import { qrSvg } from '../qr.js';
import { t, LANGS, lang, setLang, dateLocale } from '../i18n.js';

/** Section affichée : profil, affichage, notifications, securite, assistants. */
defineProps({ section: String });

const name = ref(state.me.displayName);
const pw = reactive({ currentPassword: '', newPassword: '' });
const status = ref(state.me.status || 'auto');
const fileInput = ref(null);
const email = ref(state.me.email ?? '');
const emailPassword = ref('');
const hasPassword = () => state.me.hasPassword !== false;

async function saveEmail() {
  await attempt(async () => {
    const r = await api.put('/me/email', { email: email.value, password: emailPassword.value });
    emailPassword.value = '';
    const { user } = await api.get('/me');
    Object.assign(state.me, user);
    if (r.sent) toast(t('Lien de confirmation envoyé à {email}', { email: email.value }), 'info');
    else toast(t('Adresse enregistrée'), 'info');
  });
}

async function resendVerification() {
  await attempt(async () => {
    await api.post('/me/email/verify');
    toast(t('Lien de confirmation envoyé'), 'info');
  });
}

async function setNotify(minutes) {
  await attempt(async () => {
    await api.put('/me/email-notifications', { minutes: Number(minutes) });
    state.me.emailNotifyMinutes = Number(minutes);
  });
}

// Assistants IA (MCP) autorisés à agir au nom de l'utilisateur.
const mcpUrl = `${serverUrl() || location.origin}/mcp`;
const grants = ref([]);
async function loadGrants() {
  grants.value = (await api.get('/oauth/grants')).grants;
}
async function revokeGrant(g) {
  await attempt(() => api.del(`/oauth/grants/${encodeURIComponent(g.clientId)}`));
  loadGrants();
}
async function copyMcpUrl() {
  await navigator.clipboard?.writeText(mcpUrl);
  toast(t('Adresse copiée'), 'info');
}
loadGrants().catch(() => {});

async function saveStatus() {
  const ok = await attempt(async () => {
    await setStatus({ status: status.value });
    return true;
  });
  if (ok) toast(t('Disponibilité enregistrée'), 'info');
}

// Fiche profil : fonction et présentation, visibles en cliquant sur son nom.
const about = reactive({ jobTitle: state.me.jobTitle ?? '', bio: state.me.bio ?? '' });
async function saveAbout() {
  const ok = await attempt(async () => {
    await setStatus({ jobTitle: about.jobTitle, bio: about.bio });
    return true;
  });
  if (ok) toast(t('Fiche enregistrée'), 'info');
}

// Double authentification : QR code à scanner, code de confirmation, codes de secours.
const tfa = ref(null);
const tfaSetup = ref(null);
const tfaCode = ref('');
const tfaCodes = ref(null);
const tfaPassword = ref('');
const loadTfa = () => api.get('/me/2fa').then((r) => (tfa.value = r)).catch(() => {});
loadTfa();
async function startTfa() {
  await attempt(async () => {
    const r = await api.post('/me/2fa/setup', { password: tfaPassword.value });
    tfaPassword.value = '';
    tfaSetup.value = { ...r, svg: qrSvg(r.uri) };
    tfaCode.value = '';
  });
}
async function enableTfa() {
  await attempt(async () => {
    const r = await api.post('/me/2fa/enable', { code: tfaCode.value });
    tfaCodes.value = r.recoveryCodes;
    tfaSetup.value = null;
    loadTfa();
  });
}
async function disableTfa() {
  if (!confirm(t('Désactiver la double authentification ?'))) return;
  const ok = await attempt(async () => {
    await api.post('/me/2fa/disable', { password: tfaPassword.value });
    return true;
  });
  if (ok) {
    tfaPassword.value = '';
    tfaCodes.value = null;
    toast(t('Double authentification désactivée'), 'info');
    loadTfa();
  }
}
async function renewCodes() {
  await attempt(async () => {
    tfaCodes.value = (await api.post('/me/2fa/recovery', { password: tfaPassword.value })).recoveryCodes;
    tfaPassword.value = '';
    loadTfa();
  });
}
function copyCodes() {
  navigator.clipboard?.writeText(tfaCodes.value.join('\n'));
  toast(t('Codes copiés'), 'info');
}

/** Recadre l'image au carré et la réduit à 256 px avant l'envoi. */
async function resize(file) {
  const bitmap = await createImageBitmap(file);
  const side = Math.min(bitmap.width, bitmap.height);
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 256;
  canvas.getContext('2d').drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, 256, 256);
  bitmap.close?.();
  const blob = await new Promise((res) => canvas.toBlob(res, 'image/webp', 0.85));
  // Navigateurs sans WebP : PNG.
  return blob?.type === 'image/webp' ? blob : new Promise((res) => canvas.toBlob(res, 'image/png'));
}

async function pickAvatar(e) {
  const file = e.target.files?.[0];
  e.target.value = '';
  if (!file) return;
  if (!file.type.startsWith('image/')) return toast(t('Choisissez une image'));
  await attempt(async () => uploadAvatar(await resize(file)));
}

const perm = ref('default');
const autostart = ref(null); // null : réglage indisponible (navigateur, mobile)
onMounted(async () => {
  perm.value = await notificationPermission().catch(() => 'unsupported');
  autostart.value = await autostartEnabled();
});

async function toggleAutostart(e) {
  const on = e.target.checked;
  await attempt(async () => {
    await setAutostart(on);
    autostart.value = on;
  });
}

async function saveName() {
  const ok = await attempt(async () => {
    await api.patch('/me', { displayName: name.value });
    return true;
  });
  if (ok) toast(t('Nom enregistré'), 'info');
}

/** Repasse par le fournisseur d'identité : au retour, équipes et accès sont à jour. */
function resyncSso() {
  sessionStorage.setItem('causerie.sso-resync', '1');
  location.href = isApp
    ? absolute(`/api/auth/sso/start?client=app&origin=${encodeURIComponent(location.origin)}`)
    : '/api/auth/sso/start';
}

async function savePassword() {
  const ok = await attempt(async () => {
    await api.patch('/me', { ...pw });
    return true;
  });
  if (ok) {
    pw.currentPassword = '';
    pw.newPassword = '';
    toast(t('Mot de passe modifié. Vos autres sessions ont été déconnectées.'), 'info');
  }
}

async function enableNotifications() {
  perm.value = await requestNotificationPermission();
}
const THEMES = [['system', t('Comme le système')], ['light', t('Clair')], ['dark', t('Sombre')]];
const SIZES = [['small', t('Petit')], ['normal', t('Normal')], ['large', t('Grand')], ['xlarge', t('Très grand')]];
</script>

<template>
  <template v-if="section === 'profil'">
    <section class="settings-card">
      <h4>{{ t('Photo') }}</h4>
      <div class="avatar-edit">
        <Avatar :user="state.me" :size="72" />
        <div>
          <input ref="fileInput" type="file" accept="image/*" hidden @change="pickAvatar" />
          <button class="btn" type="button" @click="fileInput.click()">{{ t('Changer la photo') }}</button>
          <button v-if="state.me.avatarUrl" class="btn" type="button" @click="attempt(removeAvatar)">{{ t('Retirer') }}</button>
        </div>
      </div>
    </section>

    <form class="settings-card form" @submit.prevent="saveName">
      <h4>{{ t('Nom affiché') }}</h4>
      <input v-model="name" maxlength="64" required :aria-label="t('Nom affiché')" />
      <p class="muted small">{{ t("Identifiant : {'@'}{nom}", { nom: state.me.username }) }}</p>
      <div class="form-actions"><button class="btn primary" :disabled="name === state.me.displayName">{{ t('Enregistrer') }}</button></div>
    </form>

    <form class="settings-card form" @submit.prevent="saveStatus">
      <h4>{{ t('Statut') }}</h4>
      <label>{{ t('Disponibilité') }}
        <select v-model="status">
          <option value="auto">{{ t("Automatique (absent après 10 min d'inactivité)") }}</option>
          <option value="busy">{{ t('Occupé') }}</option>
          <option value="away">{{ t('Absent') }}</option>
        </select>
      </label>
      <div class="form-actions"><button class="btn" :disabled="status === (state.me.status || 'auto')">{{ t('Enregistrer') }}</button></div>
    </form>

    <section class="settings-card">
      <h4>{{ t('Statut personnalisé') }}</h4>
      <StatusEditor />
    </section>

    <form class="settings-card form" @submit.prevent="saveAbout">
      <h4>{{ t('Fiche profil') }}</h4>
      <label>{{ t('Fonction') }}<input v-model="about.jobTitle" maxlength="100" :placeholder="t('ex. Responsable formation')" /></label>
      <label>{{ t('Présentation') }}<textarea v-model="about.bio" maxlength="500" rows="3" :placeholder="t('Ce que les autres doivent savoir de vous')" /></label>
      <p class="muted small">{{ t('Visible par les personnes qui cliquent sur votre nom.') }}</p>
      <div class="form-actions"><button class="btn">{{ t('Enregistrer la fiche') }}</button></div>
    </form>

    <form class="settings-card form" @submit.prevent="saveEmail">
      <h4>{{ t('Adresse email') }}</h4>
      <input v-model="email" type="email" autocomplete="email" :placeholder="t('nom{\'@\'}exemple.fr')" :aria-label="t('Adresse email')" />
      <p v-if="state.me.email && state.me.emailVerified" class="muted small"><Icon name="check" :size="13" /> {{ t('Adresse confirmée.') }}</p>
      <p v-else-if="state.me.email" class="muted small">
        {{ t('Adresse pas encore confirmée.') }}
        <button v-if="state.me.mailEnabled" type="button" class="link" @click="resendVerification">{{ t('Renvoyer le lien') }}</button>
      </p>
      <label v-if="hasPassword() && email !== (state.me.email ?? '')">{{ t("Mot de passe (pour changer d'adresse)") }}
        <input v-model="emailPassword" type="password" autocomplete="current-password" />
      </label>
      <div class="form-actions">
        <button class="btn" :disabled="email === (state.me.email ?? '') || (hasPassword() && !emailPassword)">{{ t("Enregistrer l'adresse") }}</button>
      </div>
    </form>
  </template>

  <template v-else-if="section === 'affichage'">
    <section class="settings-card form">
      <p class="muted small">{{ t('Ces réglages, comme la présentation de la liste des conversations, sont propres à cet appareil.') }}</p>
      <h4>{{ t('Thème') }}</h4>
      <div class="segmented">
        <button v-for="o in THEMES" :key="o[0]" type="button" :class="{ active: (state.me.prefs?.theme || 'system') === o[0] }"
          @click="attempt(() => setPrefs({ theme: o[0] }))">{{ o[1] }}</button>
      </div>
      <h4>{{ t('Taille du texte') }}</h4>
      <div class="segmented">
        <button v-for="o in SIZES" :key="o[0]" type="button" :class="{ active: (state.me.prefs?.textSize || 'normal') === o[0] }"
          @click="attempt(() => setPrefs({ textSize: o[0] }))">{{ o[1] }}</button>
      </div>
      <h4>{{ t('Langue') }}</h4>
      <div class="segmented">
        <button v-for="l in LANGS" :key="l.id" type="button" :class="{ active: lang() === l.id }"
          @click="setLang(l.id)">{{ l.label }}</button>
      </div>
      <p class="muted small">{{ t('La langue est propre à cet appareil.') }}</p>
    </section>
    <section class="settings-card form">
      <h4>{{ t('Confidentialité') }}</h4>
      <label class="check"><input type="checkbox" :checked="state.me.prefs?.readReceipts !== false"
        @change="attempt(() => setPrefs({ readReceipts: $event.target.checked }))" /> {{ t('Accusés de lecture') }}</label>
      <p class="muted small">{{ t("Les autres voient jusqu'où vous avez lu (« Vu »). Si vous les coupez, vous ne voyez plus non plus ceux des autres.") }}</p>
    </section>
    <section v-if="autostart !== null" class="settings-card form">
      <h4>{{ t('Application') }}</h4>
      <label class="check"><input type="checkbox" :checked="autostart" @change="toggleAutostart" /> {{ t("Lancer Causerie au démarrage de l'ordinateur") }}</label>
      <p class="muted small">{{ t("Fermer la fenêtre ne quitte pas Causerie : l'application reste près de l'horloge. Pour quitter, clic droit sur son icône.") }}</p>
    </section>
  </template>

  <template v-else-if="section === 'notifications'">
    <section class="settings-card form">
      <h4>{{ t('Sur cet appareil') }}</h4>
      <p v-if="perm === 'granted'" class="muted"><Icon name="check" :size="14" /> {{ t('Activées pour les messages directs et les mentions.') }}</p>
      <p v-else-if="perm === 'denied'" class="muted">{{ t('Bloquées : autorisez-les dans les réglages du navigateur ou du système.') }}</p>
      <p v-else-if="perm === 'unsupported'" class="muted">{{ t('Cet environnement ne gère pas les notifications.') }}</p>
      <div v-else><button class="btn" @click="enableNotifications"><Icon name="bell" :size="16" /> {{ t('Activer les notifications') }}</button></div>
      <p class="muted small">{{ t('Chaque salon a son propre réglage : clic droit sur le salon, puis « Notifications ».') }}</p>
    </section>
    <section v-if="state.me.mailEnabled" class="settings-card form">
      <h4>{{ t('Par email') }}</h4>
      <label>{{ t("Si je suis absent, m'envoyer mes mentions et messages directs non lus") }}
        <select :value="state.me.emailNotifyMinutes" @change="setNotify($event.target.value)">
          <option :value="15">{{ t('après 15 minutes') }}</option>
          <option :value="60">{{ t('après 1 heure') }}</option>
          <option :value="240">{{ t('après 4 heures') }}</option>
          <option :value="1440">{{ t('après 1 jour') }}</option>
          <option :value="0">{{ t('jamais') }}</option>
        </select>
      </label>
      <p v-if="!state.me.emailVerified" class="muted small">{{ t("Il faut d'abord une adresse confirmée (section Profil).") }}</p>
    </section>
  </template>

  <template v-else-if="section === 'securite'">
    <form v-if="state.me.hasPassword !== false" class="settings-card form" @submit.prevent="savePassword">
      <h4>{{ t('Mot de passe') }}</h4>
      <label>{{ t('Mot de passe actuel') }}<input v-model="pw.currentPassword" type="password" autocomplete="current-password" required /></label>
      <label>{{ t('Nouveau mot de passe') }}<input v-model="pw.newPassword" type="password" autocomplete="new-password" minlength="8" required /></label>
      <p class="muted small">{{ t('Changer de mot de passe déconnecte vos autres sessions.') }}</p>
      <div class="form-actions"><button class="btn">{{ t('Changer le mot de passe') }}</button></div>
    </form>
    <section v-else class="settings-card">
      <p class="muted">{{ t("Vous vous connectez par SSO : votre mot de passe se gère chez votre fournisseur d'identité.") }}</p>
    </section>

    <section v-if="state.me.ssoName" class="settings-card form">
      <h4>{{ t('Synchronisation avec {nom}', { nom: state.me.ssoName }) }}</h4>
      <p class="muted small">{{ t("Vos équipes et vos accès suivent votre fournisseur d'identité à chaque connexion.") }}
        {{ t("Si un changement n'apparaît pas encore ici, relancez la synchronisation : vous passez par le fournisseur puis revenez ici.") }}</p>
      <p v-if="state.ssoSync" class="notice" :class="state.ssoSync.found && state.ssoSync.teams.length ? 'ok' : 'warn'" role="status">
        <strong>{{ t('Dernière synchronisation') }}</strong> — {{ ssoSyncText(state.ssoSync) }}
      </p>
      <div class="form-actions"><button type="button" class="btn" @click="resyncSso">{{ t('Resynchroniser maintenant') }}</button></div>
    </section>

    <section v-if="state.me.hasPassword !== false && tfa" class="settings-card form">
      <h4>{{ t('Double authentification') }}</h4>
      <template v-if="tfaCodes">
        <p><strong>{{ t('Gardez ces codes de secours en lieu sûr.') }}</strong>
          {{ t("Chacun permet une connexion si vous n'avez plus votre téléphone, une seule fois. Ils ne seront plus affichés.") }}</p>
        <ul class="recovery-codes"><li v-for="c in tfaCodes" :key="c"><code>{{ c }}</code></li></ul>
        <div class="form-actions">
          <button type="button" class="btn" @click="copyCodes">{{ t('Copier') }}</button>
          <button type="button" class="btn primary" @click="tfaCodes = null">{{ t("C'est noté") }}</button>
        </div>
      </template>
      <template v-else-if="tfa.enabled">
        <p class="tfa-on">✓ {{ t('Active : un code à 6 chiffres de votre application vous est demandé à chaque connexion.') }}</p>
        <p class="muted small">{{ t('{n} code de secours restant. | {n} codes de secours restants.', tfa.recoveryLeft) }}</p>
        <label>{{ t('Mot de passe (pour modifier)') }}<input v-model="tfaPassword" type="password" autocomplete="current-password" /></label>
        <div class="form-actions">
          <button type="button" class="btn" :disabled="!tfaPassword" @click="renewCodes">{{ t('Nouveaux codes de secours') }}</button>
          <button type="button" class="btn danger" :disabled="!tfaPassword" @click="disableTfa">{{ t('Désactiver') }}</button>
        </div>
      </template>
      <template v-else-if="tfaSetup">
        <p>{{ t("1. Scannez ce QR code avec une application d'authentification (Google Authenticator, Microsoft Authenticator, FreeOTP, Aegis…).") }}</p>
        <div class="tfa-qr" v-html="tfaSetup.svg" />
        <i18n-t keypath="Pas de caméra ? Saisissez cette clé dans l'application : {cle}" tag="p" class="muted small" scope="global"><template #cle><code class="tfa-secret">{{ tfaSetup.secret }}</code></template></i18n-t>
        <label>{{ t("2. Code à 6 chiffres affiché par l'application") }}
          <input v-model="tfaCode" inputmode="numeric" autocomplete="one-time-code" maxlength="7" placeholder="123456" @keydown.enter.prevent="enableTfa" />
        </label>
        <div class="form-actions">
          <button type="button" class="btn" @click="tfaSetup = null">{{ t('Annuler') }}</button>
          <button type="button" class="btn primary" :disabled="tfaCode.replace(/\s/g, '').length !== 6" @click="enableTfa">{{ t('Activer') }}</button>
        </div>
      </template>
      <template v-else>
        <p class="muted small">{{ t('En plus du mot de passe, un code à 6 chiffres donné par une application de votre téléphone vous sera demandé : un mot de passe volé ne suffira plus.') }}</p>
        <label>{{ t("Mot de passe (pour l'activer)") }}<input v-model="tfaPassword" type="password" autocomplete="current-password" /></label>
        <div class="form-actions">
          <button type="button" class="btn primary" :disabled="!tfaPassword" @click="startTfa">{{ t('Activer la double authentification') }}</button>
        </div>
      </template>
    </section>
  </template>

  <template v-else-if="section === 'assistants'">
    <section class="settings-card form">
      <h4>{{ t('Adresse du serveur') }}</h4>
      <p class="muted small">{{ t("Un assistant compatible MCP (Claude, Cursor…) peut lire et, si vous l'autorisez, écrire dans vos salons.") }}
        {{ t('Ajoutez-y cette adresse ; il vous demandera votre accord.') }}</p>
      <div class="mcp-url"><code>{{ mcpUrl }}</code><button class="btn small" type="button" @click="copyMcpUrl">{{ t('Copier') }}</button></div>
    </section>
    <section class="settings-card form">
      <h4>{{ t('Assistants autorisés') }}</h4>
      <ul v-if="grants.length" class="grant-list">
        <li v-for="g in grants" :key="g.clientId">
          <span><strong>{{ g.name }}</strong>
            <span class="muted small"> · {{ g.scope.includes('write') ? t('lecture et écriture') : t('lecture seule') }}{{ g.scope.includes('admin') ? ' · ' + t('administration') : '' }}
              · {{ t('depuis le {date}', { date: new Date(g.since).toLocaleDateString(dateLocale()) }) }}</span></span>
          <button class="btn small" type="button" @click="revokeGrant(g)">{{ t("Retirer l'accès") }}</button>
        </li>
      </ul>
      <p v-else class="muted small">{{ t('Aucun assistant autorisé.') }}</p>
    </section>
  </template>
</template>
