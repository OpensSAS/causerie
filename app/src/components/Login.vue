<script setup>
import { onMounted, reactive, ref } from 'vue';
import { api, absolute, isApp, serverUrl, setServerUrl, setToken } from '../api.js';
import { startSession, ssoError, emailNotice } from '../store.js';
import { branding, loadBranding, logoUrl } from '../branding.js';
import { renderMarkdown } from '../markdown.js';

const cfg = ref(null);
const mode = ref('login');
const form = reactive({ server: serverUrl(), username: '', displayName: '', password: '', email: '', code: '' });

// Lien d'invitation : …/?invite=<jeton>
const inviteToken = new URLSearchParams(location.search).get('invite');
const invite = ref(null); // { note, emailDomains, emailRequired } ou { error }
async function loadInvite() {
  if (!inviteToken) return;
  try {
    invite.value = await api.get(`/invites/${encodeURIComponent(inviteToken)}`);
    mode.value = 'invite';
  } catch (err) {
    invite.value = { error: err.message };
  }
}
onMounted(loadInvite);

// Lien « nouveau mot de passe » reçu par email : …/?reset=<jeton>
const resetToken = new URLSearchParams(location.search).get('reset');
if (resetToken) mode.value = 'reset';
const info = ref(emailNotice.value && !emailNotice.error ? emailNotice.value : '');
if (emailNotice.value) emailNotice.value = '';

async function sendForgot() {
  await api.post('/auth/password/forgot', { login: form.username });
  info.value = 'Si un compte correspond, avec une adresse email confirmée, un lien vient de lui être envoyé (valable une heure).';
  mode.value = 'login';
}

async function sendReset() {
  await api.post('/auth/password/reset', { token: resetToken, password: form.password });
  history.replaceState(null, '', location.pathname);
  info.value = 'Mot de passe changé : connectez-vous avec le nouveau.';
  form.password = '';
  mode.value = 'login';
}
const error = ref(ssoError.value);
const busy = ref(false);

async function loadConfig() {
  cfg.value = null;
  if (isApp && !serverUrl()) return;
  try {
    if (isApp) loadBranding();
    cfg.value = await api.get('/config');
    if (cfg.value.needsSetup) mode.value = 'register';
  } catch {
    cfg.value = { registration: false };
  }
}

onMounted(loadConfig);

async function submit() {
  error.value = '';
  busy.value = true;
  try {
    if (isApp) {
      // L'application doit d'abord savoir à quel serveur s'adresser.
      const url = setServerUrl(form.server);
      if (!url) throw new Error('Indiquez l’adresse du serveur');
      await loadConfig();
    }
    if (mode.value === 'forgot') return await sendForgot();
    if (mode.value === 'reset') return await sendReset();
    const body = { username: form.username, password: form.password, client: isApp ? 'app' : undefined };
    // Double authentification : 2e étape, même requête avec le code à 6 chiffres (ou un code de secours).
    if (mode.value === 'code') body.code = form.code.trim();
    else if (mode.value !== 'login') body.displayName = form.displayName;
    let url = mode.value === 'login' || mode.value === 'code' ? '/auth/login' : '/auth/register';
    if (mode.value === 'invite') {
      url = `/invites/${encodeURIComponent(inviteToken)}/accept`;
      body.email = form.email;
    }
    const { user, token, twoFactor } = await api.post(url, body);
    if (twoFactor) {
      mode.value = 'code';
      form.code = '';
      return;
    }
    if (token) setToken(token);
    if (inviteToken) history.replaceState(null, '', location.pathname);
    await startSession(user);
  } catch (err) {
    error.value = err.message;
  } finally {
    busy.value = false;
  }
}

/** Connexion SSO : toute la fenêtre part chez le fournisseur, puis revient ici. */
function sso() {
  if (isApp) {
    const url = setServerUrl(form.server);
    if (!url) {
      error.value = 'Indiquez l’adresse du serveur';
      return;
    }
    location.href = absolute(`/api/auth/sso/start?client=app&origin=${encodeURIComponent(location.origin)}`);
  } else {
    if (location.search.includes('oauth_authorize')) sessionStorage.setItem('causerie.after-sso', location.pathname + location.search);
    location.href = '/api/auth/sso/start';
  }
}

function toggleMode() {
  mode.value = mode.value === 'login' ? 'register' : 'login';
  error.value = '';
}
</script>

<template>
  <div class="login" :class="{ 'has-background': branding.backgroundUrl }"
    :style="branding.backgroundUrl ? { backgroundImage: `url(${absolute(branding.backgroundUrl)})` } : null">
    <form class="login-card" @submit.prevent="submit">
      <div class="login-brand">
        <img :src="logoUrl()" alt="" height="44" />
        <h1>{{ branding.login?.title || branding.siteName }}</h1>
      </div>
      <div v-if="branding.login?.text" class="login-welcome message-body" v-html="renderMarkdown(branding.login.text)" />
      <label v-if="isApp">
        Adresse du serveur
        <input v-model="form.server" inputmode="url" autocapitalize="off" autocomplete="url"
          placeholder="ex. chat.mon-entreprise.fr" required @change="setServerUrl(form.server); loadConfig()" />
      </label>
      <p v-if="cfg?.needsSetup" class="login-note">Premier démarrage : ce compte sera l'administrateur.</p>
      <p v-if="info" class="login-note">{{ info }}</p>
      <p v-if="mode === 'forgot'" class="login-note">Indiquez votre identifiant ou votre adresse email : vous recevrez un lien pour choisir un nouveau mot de passe.</p>
      <p v-if="mode === 'reset'" class="login-note">Choisissez votre nouveau mot de passe (8 caractères au moins).</p>
      <p v-if="invite?.error" class="form-error">{{ invite.error }}</p>
      <p v-else-if="mode === 'invite'" class="login-note">
        Vous êtes invité{{ invite.note ? ` (${invite.note})` : '' }} : choisissez votre identifiant et votre mot de passe.
        <template v-if="invite.guest"><br />Compte invité{{ invite.guestDays ? `, valable ${invite.guestDays} jours` : '' }} :
          vous verrez seulement les canaux où l'on vous a ajouté.</template>
      </p>
      <template v-if="cfg?.sso && mode === 'login'">
        <button type="button" class="btn sso-btn" @click="sso">Se connecter avec {{ cfg.sso.name }}</button>
        <div class="login-or"><span>ou avec un identifiant</span></div>
      </template>
      <template v-if="mode === 'code'">
        <p class="muted small">Ouvrez votre application d'authentification et saisissez le code affiché pour
          <strong>{{ form.username }}</strong>. Sans téléphone : un code de secours.</p>
        <label>Code de vérification
          <input v-model="form.code" inputmode="numeric" autocomplete="one-time-code" autofocus maxlength="12" placeholder="123456" required />
        </label>
      </template>
      <label v-if="mode !== 'reset' && mode !== 'code'">
        {{ mode === 'forgot' ? 'Identifiant ou adresse email' : 'Identifiant' }}
        <input v-model="form.username" :autofocus="!isApp || !!form.server" autocapitalize="off" autocomplete="username" required />
      </label>
      <label v-if="mode === 'invite'">
        Adresse email{{ invite.emailRequired ? '' : ' (facultatif)' }}
        <input v-if="invite.email" :value="invite.email" type="email" disabled />
        <input v-else v-model="form.email" type="email" autocomplete="email" :required="invite.emailRequired"
          :placeholder="invite.emailDomains.length ? invite.emailDomains.map((d) => 'nom@' + d).join(' ou ') : ''" />
      </label>
      <label v-if="mode === 'register' || mode === 'invite'">
        Nom affiché
        <input v-model="form.displayName" autocomplete="name" placeholder="Ex. Marie Dupont" />
      </label>
      <label v-if="mode !== 'forgot' && mode !== 'code'">
        {{ mode === 'reset' ? 'Nouveau mot de passe' : 'Mot de passe' }}
        <input v-model="form.password" type="password" :autocomplete="mode === 'login' ? 'current-password' : 'new-password'"
          :minlength="mode !== 'login' ? 8 : undefined" required />
      </label>
      <p v-if="error" class="form-error">{{ error }}</p>
      <button class="btn primary" :disabled="busy">
        {{ { login: 'Se connecter', code: 'Valider', forgot: 'Recevoir le lien', reset: 'Changer le mot de passe' }[mode] ?? 'Créer le compte' }}
      </button>
      <button v-if="mode === 'login' && cfg?.mail" type="button" class="link" @click="mode = 'forgot'; info = ''">Mot de passe oublié ?</button>
      <button v-if="mode === 'forgot' || mode === 'reset' || mode === 'code'" type="button" class="link" @click="mode = 'login'">Retour à la connexion</button>
      <button v-if="mode === 'invite'" type="button" class="link" @click="mode = 'login'">J'ai déjà un compte</button>
      <button v-else-if="cfg?.registration && !cfg.needsSetup && (mode === 'login' || mode === 'register')" type="button" class="link" @click="toggleMode">
        {{ mode === 'login' ? 'Pas encore de compte ? Créer un compte' : "J'ai déjà un compte" }}
      </button>
    </form>
  </div>
</template>
