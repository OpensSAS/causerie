<script setup>
/** Écran d'accueil (aucune conversation ouverte) : texte, liens et canaux conseillés, choisis par l'administrateur. */
import { onMounted, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, openRoom, joinRoom, attempt } from '../store.js';
import { branding, logoUrl } from '../branding.js';
import { renderMarkdown } from '../markdown.js';
import { t } from '../i18n.js';
import Icon from './Icon.vue';

const emit = defineEmits(['menu', 'modal']);
const home = ref(null);
const load = () => api.get('/branding/home').then((h) => (home.value = h)).catch(() => (home.value = { links: [], rooms: [] }));
onMounted(load);
// Réglages changés par l'administrateur : on recharge.
watch(() => [branding.siteName, branding.logoUrl, state.homeVersion], load);

async function go(r) {
  if (r.joined || state.rooms[r.id]) return openRoom(r.id);
  await attempt(() => joinRoom(r.id));
}
</script>

<template>
  <main class="room home-view">
    <button class="icon-btn mobile-only menu-btn" @click="emit('menu')"><Icon name="menu" /></button>
    <div class="home-content">
      <header class="home-head">
        <img :src="logoUrl()" alt="" class="home-logo" />
        <h1>{{ home?.title || t('Bienvenue sur {nom}', { nom: branding.siteName }) }}</h1>
      </header>
      <div v-if="home?.text" class="home-text message-body" v-html="renderMarkdown(home.text, state.me.username)" />
      <p v-else-if="home" class="muted">{{ t('Choisissez une conversation à gauche, ou commencez-en une.') }}</p>

      <section v-if="home?.links.length" class="home-section">
        <h2>{{ t('Liens utiles') }}</h2>
        <div class="home-links">
          <a v-for="l in home.links" :key="l.url" :href="l.url" target="_blank" rel="noopener noreferrer" class="home-link">
            <Icon name="link" :size="16" /> <span>{{ l.label }}</span>
          </a>
        </div>
      </section>

      <section v-if="home?.rooms.length" class="home-section">
        <h2>{{ t('Canaux conseillés') }}</h2>
        <ul class="home-rooms">
          <li v-for="r in home.rooms" :key="r.id">
            <Icon name="hash" />
            <span><strong>{{ r.name }}</strong><small>{{ r.topic || t('{n} membre | {n} membres', r.memberCount) }}</small></span>
            <button class="btn small" :class="{ primary: !(r.joined || state.rooms[r.id]) }" @click="go(r)">
              {{ r.joined || state.rooms[r.id] ? t('Ouvrir') : t('Rejoindre') }}
            </button>
          </li>
        </ul>
      </section>

      <div class="home-actions">
        <button v-if="state.me.role !== 'guest'" class="btn" @click="emit('modal', 'browse')"><Icon name="compass" :size="16" /> {{ t('Parcourir les canaux') }}</button>
        <button class="btn" @click="emit('modal', 'newDm')"><Icon name="users" :size="16" /> {{ t("Écrire à quelqu'un") }}</button>
      </div>
    </div>
  </main>
</template>
