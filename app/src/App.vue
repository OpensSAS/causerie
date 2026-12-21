<script setup>
import { onMounted, ref, watch, watchEffect } from 'vue';
import { state, boot, unreadTotal } from './store.js';
import { branding } from './branding.js';
import { setUnreadBadge } from './native.js';
import Login from './components/Login.vue';
import OAuthAuthorize from './components/OAuthAuthorize.vue';
import TopBar from './components/TopBar.vue';
import { wide } from './viewport.js';
import Sidebar from './components/Sidebar.vue';
import RoomView from './components/RoomView.vue';
import SidePanel from './components/SidePanel.vue';
import ColResizer from './components/ColResizer.vue';
import { columns } from './columns.js';
import Modals from './modals/Modals.vue';
import SettingsView from './settings/SettingsView.vue';
import ProfileCard from './components/ProfileCard.vue';

const modal = ref(null);

// Réglages : une page à part (pas une fenêtre par-dessus), avec son adresse #reglages/<section>
// pour que le bouton Retour du navigateur ramène aux conversations.
const settings = ref(null);
const fromHash = () => (location.hash.match(/^#reglages\/?([\w-]*)/)?.[1] ?? null);
settings.value = fromHash();
window.addEventListener('popstate', () => (settings.value = fromHash()));
function openSettings(section) {
  if (settings.value === null) history.pushState({ settings: true }, '', `#reglages/${section}`);
  else history.replaceState(history.state, '', `#reglages/${section}`);
  settings.value = section;
}
function closeSettings() {
  if (history.state?.settings) history.back();
  else history.replaceState(null, '', location.pathname + location.search);
  settings.value = null;
}
function onModal(name) {
  if (name === 'profile') openSettings('profil');
  else if (name === 'admin') openSettings('comptes');
  else if (name.startsWith('settings:')) openSettings(name.slice(9));
  else {
    // Partage reçu pendant qu'on est dans les réglages : on revient aux conversations.
    if (name === 'share' && settings.value !== null) closeSettings();
    modal.value = name;
  }
}
// Autorisation d'un assistant IA (OAuth) : page à part, après connexion.
// Fenêtres demandées depuis le magasin (un message, un profil…).
watch(() => state.modalRequest, (name) => {
  if (!name) return;
  onModal(name);
  state.modalRequest = null;
}, { immediate: true });
// Fiche profil ouverte : fermée en passant aux réglages.
watch(settings, () => (state.profileCard = null));
const authorizing = new URLSearchParams(location.search).has('oauth_authorize');
const navOpen = ref(false);

onMounted(boot);

// Compteur de non-lus (messages directs, mentions, fils suivis) dans le titre de la fenêtre.
watchEffect(() => {
  const unread = unreadTotal();
  document.title = unread ? `(${unread}) ${branding.siteName}` : branding.siteName;
  setUnreadBadge(state.me ? unread : 0);
});
</script>

<template>
  <div v-if="!state.booted" class="splash" />
  <template v-else>
    <OAuthAuthorize v-if="state.me && authorizing" />
    <template v-else-if="state.me">
      <!-- Les conversations restent affichées sous la page des réglages : on y revient là où on les avait laissées. -->
      <div class="app" :inert="settings !== null" :class="{ 'with-panel': state.panel, 'nav-open': navOpen, 'has-topbar': wide }"
        :style="{ '--side-w': columns.left + 'px', '--panel-w': columns.right + 'px' }">
        <TopBar v-if="wide" @modal="onModal" />
        <Sidebar @modal="onModal" @navigate="navOpen = false" />
        <div class="nav-scrim" @click="navOpen = false" />
        <RoomView @modal="onModal" @menu="navOpen = true" />
        <SidePanel @modal="onModal" />
        <ColResizer side="left" />
        <ColResizer v-if="state.panel" side="right" />
        <Modals :modal="modal" @close="modal = null" />
        <ProfileCard v-if="state.profileCard" :key="state.profileCard.userId" />
      </div>
      <SettingsView v-if="settings !== null" :section="settings" @section="openSettings" @close="closeSettings" />
    </template>
    <Login v-else />
  </template>
  <div v-if="state.toast" class="toast" :class="state.toast.kind" role="status">{{ state.toast.text }}</div>
</template>
