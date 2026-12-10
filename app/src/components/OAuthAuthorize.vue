<script setup>
import { onMounted, ref } from 'vue';
import { api } from '../api.js';
import { state } from '../store.js';

// Page ouverte par un assistant IA (Claude, Cursor…) qui demande l'accès au compte (OAuth).
const { oauth_authorize: _, ...params } = Object.fromEntries(new URLSearchParams(location.search));
const info = ref(null);
const error = ref('');
const access = ref('read');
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
    const { redirect } = await api.post('/oauth/decide', { ...params, granted: allow ? access.value : undefined });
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
        <p class="consent-title"><strong>{{ info.clientName }}</strong> demande l'accès à votre compte</p>
        <p class="muted small">Connecté en tant que {{ state.me.displayName }} (@{{ state.me.username }}).
          Retour ensuite vers <strong>{{ info.redirectHost }}</strong>.</p>
        <p class="muted small">Le nom ci-dessus est choisi par l'application elle-même : fiez-vous à l'adresse de retour,
          et n'autorisez que si vous venez de lancer cette connexion.</p>
        <fieldset class="consent-choices">
          <label class="consent-choice">
            <input v-model="access" type="radio" value="read" />
            <span><strong>Lecture seule</strong><br />
              <span class="muted small">Lire vos salons, fils et messages directs, et y rechercher.</span></span>
          </label>
          <label v-if="info.scopes.includes('write')" class="consent-choice">
            <input v-model="access" type="radio" value="read write" />
            <span><strong>Lecture et écriture</strong><br />
              <span class="muted small">En plus : publier des messages et des réactions en votre nom.</span></span>
          </label>
        </fieldset>
        <p class="muted small">Uniquement dans les salons dont vous êtes membre. Vous pourrez retirer cet accès à tout moment
          depuis votre profil (« Assistants IA »).</p>
        <div class="form-actions">
          <button class="btn" :disabled="busy" @click="decide(false)">Refuser</button>
          <button class="btn primary" :disabled="busy" @click="decide(true)">Autoriser</button>
        </div>
      </template>
      <p v-else class="muted">Chargement…</p>
    </div>
  </div>
</template>
