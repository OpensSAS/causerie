<script setup>
import { onMounted, ref } from 'vue';
import { api } from '../api.js';
import { state } from '../store.js';
import { t } from '../i18n.js';

// Page ouverte par un assistant IA (Claude, Cursor…) qui demande l'accès au compte (OAuth).
const { oauth_authorize: _, ...params } = Object.fromEntries(new URLSearchParams(location.search));
const info = ref(null);
const error = ref('');
const access = ref('read');
// Réglages du serveur : proposé aux seuls administrateurs, jamais coché d'office.
const admin = ref(false);
const busy = ref(false);

onMounted(async () => {
  try {
    info.value = await api.get(`/oauth/request?${new URLSearchParams(params)}`);
    access.value = info.value.scopes.includes('write') ? 'read write' : 'read';
  } catch (err) {
    error.value = err.message;
  }
});

async function decide(allow) {
  busy.value = true;
  try {
    const { redirect } = await api.post('/oauth/decide', { ...params, granted: allow ? access.value + (admin.value ? ' admin' : '') : undefined });
    location.href = redirect;
  } catch (err) {
    error.value = err.message;
    busy.value = false;
  }
}
</script>

<template>
  <div class="login">
    <div class="login-card consent">
      <div class="login-brand">
        <img src="/favicon.svg" alt="" width="44" height="44" />
        <h1>Causerie</h1>
      </div>
      <p v-if="error" class="form-error">{{ error }}</p>
      <template v-else-if="info">
        <i18n-t keypath="{app} demande l'accès à votre compte" tag="p" class="consent-title" scope="global">
          <template #app><strong>{{ info.clientName }}</strong></template>
        </i18n-t>
        <i18n-t keypath="Connecté en tant que {nom} ({'@'}{identifiant}). Retour ensuite vers {hote}." tag="p" class="muted small" scope="global">
          <template #nom>{{ state.me.displayName }}</template>
          <template #identifiant>{{ state.me.username }}</template>
          <template #hote><strong>{{ info.redirectHost }}</strong></template>
        </i18n-t>
        <p class="muted small">{{ t("Le nom ci-dessus est choisi par l'application elle-même : fiez-vous à l'adresse de retour, et n'autorisez que si vous venez de lancer cette connexion.") }}</p>
        <fieldset class="consent-choices">
          <label class="consent-choice">
            <input v-model="access" type="radio" value="read" />
            <span><strong>{{ t('Lecture seule') }}</strong><br />
              <span class="muted small">{{ t('Lire vos salons, fils et messages directs, et y rechercher.') }}</span></span>
          </label>
          <label v-if="info.scopes.includes('write')" class="consent-choice">
            <input v-model="access" type="radio" value="read write" />
            <span><strong>{{ t('Lecture et écriture') }}</strong><br />
              <span class="muted small">{{ t('En plus : publier des messages et des réactions en votre nom.') }}</span></span>
          </label>
        </fieldset>
        <label v-if="info.scopes.includes('admin')" class="consent-choice">
          <input v-model="admin" type="checkbox" />
          <span><strong>{{ t('Administration') }}</strong><br />
            <span class="muted small">{{ t("En plus : lire et modifier les modèles d'emails du serveur. À n'accorder qu'à un assistant en qui vous avez toute confiance.") }}</span></span>
        </label>
        <p class="muted small">{{ t('Uniquement dans les salons dont vous êtes membre. Vous pourrez retirer cet accès à tout moment depuis votre profil (« Assistants IA »).') }}</p>
        <div class="form-actions">
          <button class="btn" :disabled="busy" @click="decide(false)">{{ t('Refuser') }}</button>
          <button class="btn primary" :disabled="busy" @click="decide(true)">{{ t('Autoriser') }}</button>
        </div>
      </template>
      <p v-else class="muted">{{ t('Chargement…') }}</p>
    </div>
  </div>
</template>
