<script setup>
import { onMounted, reactive, ref } from 'vue';
import { notificationPermission, requestNotificationPermission, autostartEnabled, setAutostart } from '../native.js';
import { api, serverUrl } from '../api.js';
import { state, attempt, toast, setStatus, setPrefs, uploadAvatar, removeAvatar } from '../store.js';
import Icon from '../components/Icon.vue';
import Avatar from '../components/Avatar.vue';
import StatusEditor from '../components/StatusEditor.vue';
import { qrSvg } from '../qr.js';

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
    if (r.sent) toast(`Lien de confirmation envoyé à ${email.value}`, 'info');
    else toast('Adresse enregistrée', 'info');
  });
}

async function resendVerification() {
  await attempt(async () => {
    await api.post('/me/email/verify');
    toast('Lien de confirmation envoyé', 'info');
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
  toast('Adresse copiée', 'info');
}
loadGrants().catch(() => {});

async function saveStatus() {
  const ok = await attempt(async () => {
    await setStatus({ status: status.value });
    return true;
  });
  if (ok) toast('Disponibilité enregistrée', 'info');
}

// Fiche profil : fonction et présentation, visibles en cliquant sur son nom.
const about = reactive({ jobTitle: state.me.jobTitle ?? '', bio: state.me.bio ?? '' });
async function saveAbout() {
  const ok = await attempt(async () => {
    await setStatus({ jobTitle: about.jobTitle, bio: about.bio });
    return true;
  });
  if (ok) toast('Fiche enregistrée', 'info');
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
  if (!confirm('Désactiver la double authentification ?')) return;
  const ok = await attempt(async () => {
    await api.post('/me/2fa/disable', { password: tfaPassword.value });
    return true;
  });
  if (ok) {
    tfaPassword.value = '';
    tfaCodes.value = null;
    toast('Double authentification désactivée', 'info');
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
  toast('Codes copiés', 'info');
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
  if (!file.type.startsWith('image/')) return toast('Choisissez une image');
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
  if (ok) toast('Nom enregistré', 'info');
}

async function savePassword() {
  const ok = await attempt(async () => {
    await api.patch('/me', { ...pw });
    return true;
  });
  if (ok) {
    pw.currentPassword = '';
    pw.newPassword = '';
    toast('Mot de passe modifié. Vos autres sessions ont été déconnectées.', 'info');
  }
}

async function enableNotifications() {
  perm.value = await requestNotificationPermission();
}
const THEMES = [['system', 'Comme le système'], ['light', 'Clair'], ['dark', 'Sombre']];
const SIZES = [['small', 'Petit'], ['normal', 'Normal'], ['large', 'Grand'], ['xlarge', 'Très grand']];
</script>

<template>
  <template v-if="section === 'profil'">
    <section class="settings-card">
      <h4>Photo</h4>
      <div class="avatar-edit">
        <Avatar :user="state.me" :size="72" />
        <div>
          <input ref="fileInput" type="file" accept="image/*" hidden @change="pickAvatar" />
          <button class="btn" type="button" @click="fileInput.click()">Changer la photo</button>
          <button v-if="state.me.avatarUrl" class="btn" type="button" @click="attempt(removeAvatar)">Retirer</button>
        </div>
      </div>
    </section>

    <form class="settings-card form" @submit.prevent="saveName">
      <h4>Nom affiché</h4>
      <input v-model="name" maxlength="64" required aria-label="Nom affiché" />
      <p class="muted small">Identifiant : @{{ state.me.username }}</p>
      <div class="form-actions"><button class="btn primary" :disabled="name === state.me.displayName">Enregistrer</button></div>
    </form>

    <form class="settings-card form" @submit.prevent="saveStatus">
      <h4>Statut</h4>
      <label>Disponibilité
        <select v-model="status">
          <option value="auto">Automatique (absent après 10 min d'inactivité)</option>
          <option value="busy">Occupé</option>
          <option value="away">Absent</option>
        </select>
      </label>
      <div class="form-actions"><button class="btn" :disabled="status === (state.me.status || 'auto')">Enregistrer</button></div>
    </form>

    <section class="settings-card">
      <h4>Statut personnalisé</h4>
      <StatusEditor />
    </section>

    <form class="settings-card form" @submit.prevent="saveAbout">
      <h4>Fiche profil</h4>
      <label>Fonction<input v-model="about.jobTitle" maxlength="100" placeholder="ex. Responsable formation" /></label>
      <label>Présentation<textarea v-model="about.bio" maxlength="500" rows="3" placeholder="Ce que les autres doivent savoir de vous" /></label>
      <p class="muted small">Visible par les personnes qui cliquent sur votre nom.</p>
      <div class="form-actions"><button class="btn">Enregistrer la fiche</button></div>
    </form>

    <form class="settings-card form" @submit.prevent="saveEmail">
      <h4>Adresse email</h4>
      <input v-model="email" type="email" autocomplete="email" placeholder="nom@exemple.fr" aria-label="Adresse email" />
      <p v-if="state.me.email && state.me.emailVerified" class="muted small"><Icon name="check" :size="13" /> Adresse confirmée.</p>
      <p v-else-if="state.me.email" class="muted small">
        Adresse pas encore confirmée.
        <button v-if="state.me.mailEnabled" type="button" class="link" @click="resendVerification">Renvoyer le lien</button>
      </p>
      <label v-if="hasPassword() && email !== (state.me.email ?? '')">Mot de passe (pour changer d'adresse)
        <input v-model="emailPassword" type="password" autocomplete="current-password" />
      </label>
      <div class="form-actions">
        <button class="btn" :disabled="email === (state.me.email ?? '') || (hasPassword() && !emailPassword)">Enregistrer l'adresse</button>
      </div>
    </form>
  </template>

  <template v-else-if="section === 'affichage'">
    <section class="settings-card form">
      <h4>Thème</h4>
      <div class="segmented">
        <button v-for="t in THEMES" :key="t[0]" type="button" :class="{ active: (state.me.prefs?.theme || 'system') === t[0] }"
          @click="attempt(() => setPrefs({ theme: t[0] }))">{{ t[1] }}</button>
      </div>
      <h4>Taille du texte</h4>
      <div class="segmented">
        <button v-for="t in SIZES" :key="t[0]" type="button" :class="{ active: (state.me.prefs?.textSize || 'normal') === t[0] }"
          @click="attempt(() => setPrefs({ textSize: t[0] }))">{{ t[1] }}</button>
      </div>
    </section>
    <section class="settings-card form">
      <h4>Confidentialité</h4>
      <label class="check"><input type="checkbox" :checked="state.me.prefs?.readReceipts !== false"
        @change="attempt(() => setPrefs({ readReceipts: $event.target.checked }))" /> Accusés de lecture</label>
      <p class="muted small">Les autres voient jusqu'où vous avez lu (« Vu »). Si vous les coupez, vous ne voyez plus non plus ceux des autres.</p>
    </section>
    <section v-if="autostart !== null" class="settings-card form">
      <h4>Application</h4>
      <label class="check"><input type="checkbox" :checked="autostart" @change="toggleAutostart" /> Lancer Causerie au démarrage de l'ordinateur</label>
      <p class="muted small">Fermer la fenêtre ne quitte pas Causerie : l'application reste près de l'horloge. Pour quitter, clic droit sur son icône.</p>
    </section>
  </template>

  <template v-else-if="section === 'notifications'">
    <section class="settings-card form">
      <h4>Sur cet appareil</h4>
      <p v-if="perm === 'granted'" class="muted"><Icon name="check" :size="14" /> Activées pour les messages directs et les mentions.</p>
      <p v-else-if="perm === 'denied'" class="muted">Bloquées : autorisez-les dans les réglages du navigateur ou du système.</p>
      <p v-else-if="perm === 'unsupported'" class="muted">Cet environnement ne gère pas les notifications.</p>
      <div v-else><button class="btn" @click="enableNotifications"><Icon name="bell" :size="16" /> Activer les notifications</button></div>
      <p class="muted small">Chaque salon a son propre réglage : clic droit sur le salon, puis « Notifications ».</p>
    </section>
    <section v-if="state.me.mailEnabled" class="settings-card form">
      <h4>Par email</h4>
      <label>Si je suis absent, m'envoyer mes mentions et messages directs non lus
        <select :value="state.me.emailNotifyMinutes" @change="setNotify($event.target.value)">
          <option :value="15">après 15 minutes</option>
          <option :value="60">après 1 heure</option>
          <option :value="240">après 4 heures</option>
          <option :value="1440">après 1 jour</option>
          <option :value="0">jamais</option>
        </select>
      </label>
      <p v-if="!state.me.emailVerified" class="muted small">Il faut d'abord une adresse confirmée (section Profil).</p>
    </section>
  </template>

  <template v-else-if="section === 'securite'">
    <form v-if="state.me.hasPassword !== false" class="settings-card form" @submit.prevent="savePassword">
      <h4>Mot de passe</h4>
      <label>Mot de passe actuel<input v-model="pw.currentPassword" type="password" autocomplete="current-password" required /></label>
      <label>Nouveau mot de passe<input v-model="pw.newPassword" type="password" autocomplete="new-password" minlength="8" required /></label>
      <p class="muted small">Changer de mot de passe déconnecte vos autres sessions.</p>
      <div class="form-actions"><button class="btn">Changer le mot de passe</button></div>
    </form>
    <section v-else class="settings-card">
      <p class="muted">Vous vous connectez par SSO : votre mot de passe se gère chez votre fournisseur d'identité.</p>
    </section>

    <section v-if="state.me.hasPassword !== false && tfa" class="settings-card form">
      <h4>Double authentification</h4>
      <template v-if="tfaCodes">
        <p><strong>Gardez ces codes de secours en lieu sûr.</strong> Chacun permet une connexion si vous n'avez plus votre téléphone,
          une seule fois. Ils ne seront plus affichés.</p>
        <ul class="recovery-codes"><li v-for="c in tfaCodes" :key="c"><code>{{ c }}</code></li></ul>
        <div class="form-actions">
          <button type="button" class="btn" @click="copyCodes">Copier</button>
          <button type="button" class="btn primary" @click="tfaCodes = null">C'est noté</button>
        </div>
      </template>
      <template v-else-if="tfa.enabled">
        <p class="tfa-on">✓ Active : un code à 6 chiffres de votre application vous est demandé à chaque connexion.</p>
        <p class="muted small">{{ tfa.recoveryLeft }} code(s) de secours restant(s).</p>
        <label>Mot de passe (pour modifier)<input v-model="tfaPassword" type="password" autocomplete="current-password" /></label>
        <div class="form-actions">
          <button type="button" class="btn" :disabled="!tfaPassword" @click="renewCodes">Nouveaux codes de secours</button>
          <button type="button" class="btn danger" :disabled="!tfaPassword" @click="disableTfa">Désactiver</button>
        </div>
      </template>
      <template v-else-if="tfaSetup">
        <p>1. Scannez ce QR code avec une application d'authentification (Google Authenticator, Microsoft Authenticator,
          FreeOTP, Aegis…).</p>
        <div class="tfa-qr" v-html="tfaSetup.svg" />
        <p class="muted small">Pas de caméra ? Saisissez cette clé dans l'application : <code class="tfa-secret">{{ tfaSetup.secret }}</code></p>
        <label>2. Code à 6 chiffres affiché par l'application
          <input v-model="tfaCode" inputmode="numeric" autocomplete="one-time-code" maxlength="7" placeholder="123456" @keydown.enter.prevent="enableTfa" />
        </label>
        <div class="form-actions">
          <button type="button" class="btn" @click="tfaSetup = null">Annuler</button>
          <button type="button" class="btn primary" :disabled="tfaCode.replace(/\s/g, '').length !== 6" @click="enableTfa">Activer</button>
        </div>
      </template>
      <template v-else>
        <p class="muted small">En plus du mot de passe, un code à 6 chiffres donné par une application de votre téléphone
          vous sera demandé : un mot de passe volé ne suffira plus.</p>
        <label>Mot de passe (pour l'activer)<input v-model="tfaPassword" type="password" autocomplete="current-password" /></label>
        <div class="form-actions">
          <button type="button" class="btn primary" :disabled="!tfaPassword" @click="startTfa">Activer la double authentification</button>
        </div>
      </template>
    </section>
  </template>

  <template v-else-if="section === 'assistants'">
    <section class="settings-card form">
      <h4>Adresse du serveur</h4>
      <p class="muted small">Un assistant compatible MCP (Claude, Cursor…) peut lire et, si vous l'autorisez, écrire dans vos salons.
        Ajoutez-y cette adresse ; il vous demandera votre accord.</p>
      <div class="mcp-url"><code>{{ mcpUrl }}</code><button class="btn small" type="button" @click="copyMcpUrl">Copier</button></div>
    </section>
    <section class="settings-card form">
      <h4>Assistants autorisés</h4>
      <ul v-if="grants.length" class="grant-list">
        <li v-for="g in grants" :key="g.clientId">
          <span><strong>{{ g.name }}</strong>
            <span class="muted small"> · {{ g.scope.includes('write') ? 'lecture et écriture' : 'lecture seule' }}
              · depuis le {{ new Date(g.since).toLocaleDateString() }}</span></span>
          <button class="btn small" type="button" @click="revokeGrant(g)">Retirer l'accès</button>
        </li>
      </ul>
      <p v-else class="muted small">Aucun assistant autorisé.</p>
    </section>
  </template>
</template>
