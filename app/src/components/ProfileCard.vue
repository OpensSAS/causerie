<script setup>
/** Fiche profil : nom, fonction, statut, présentation, et raccourcis (message, appel). */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { state, attempt, openDm, startCall } from '../store.js';
import { t, dateLocale } from '../i18n.js';
import Avatar from './Avatar.vue';
import Emoji from './Emoji.vue';
import Icon from './Icon.vue';

const card = ref(null);
const user = computed(() => state.users[state.profileCard?.userId]);
const isMe = computed(() => user.value?.id === state.me.id);
const PRESENCE = { online: t('En ligne'), away: t('Absent'), busy: t('Occupé'), offline: t('Hors ligne') };
const presence = computed(() => {
  const u = user.value;
  if (!u?.online) return 'offline';
  return u.presence && u.presence !== 'offline' ? u.presence : 'online';
});
const ROLES = { admin: t('Administrateur'), guest: t('Invité') };
const until = computed(() => (user.value?.statusUntil
  ? new Date(user.value.statusUntil).toLocaleString(dateLocale(), { weekday: 'long', hour: '2-digit', minute: '2-digit' })
  : ''));

// Position : près de l'élément cliqué, sans déborder de la fenêtre.
const style = computed(() => {
  const p = state.profileCard;
  const x = Math.min(p.x, window.innerWidth - 330);
  const y = Math.min(p.y, window.innerHeight - 360);
  return { left: `${Math.max(8, x)}px`, top: `${Math.max(8, y)}px` };
});

const close = () => (state.profileCard = null);
function onDoc(e) {
  if (card.value && !card.value.contains(e.target)) close();
}
const onKey = (e) => e.key === 'Escape' && close();
onMounted(() => {
  setTimeout(() => document.addEventListener('click', onDoc), 0);
  document.addEventListener('keydown', onKey);
});
onBeforeUnmount(() => {
  document.removeEventListener('click', onDoc);
  document.removeEventListener('keydown', onKey);
});

async function message() {
  const id = user.value.id;
  close();
  await attempt(() => openDm(id));
}
async function call(kind) {
  const id = user.value.id;
  close();
  await attempt(async () => {
    const room = await openDm(id);
    await startCall(room.id, kind);
  });
}
</script>

<template>
  <div v-if="user" ref="card" class="profile-card popover" :style="style" role="dialog" :aria-label="t('Profil de {nom}', { nom: user.displayName })">
    <div class="profile-card-head">
      <Avatar :user="user" :size="64" :online="!!user.online" />
      <div>
        <strong class="profile-name">{{ user.displayName }}</strong>
        <div class="muted small">@{{ user.username }}<span v-if="ROLES[user.role]"> · {{ ROLES[user.role] }}</span></div>
        <div v-if="user.jobTitle" class="profile-job">{{ user.jobTitle }}</div>
        <div class="muted small"><span class="presence-dot" :class="presence" /> {{ PRESENCE[presence] }}</div>
      </div>
    </div>
    <p v-if="user.statusText" class="profile-status">
      <Emoji v-if="user.statusEmoji" :value="user.statusEmoji" /> {{ user.statusText }}
      <small v-if="until" class="muted">· {{ t('jusqu’à {date}', { date: until }) }}</small>
    </p>
    <p v-if="user.bio" class="profile-bio">{{ user.bio }}</p>
    <div v-if="!isMe && !user.bot" class="profile-actions">
      <button class="btn primary" @click="message"><Icon name="send" :size="15" /> {{ t('Message') }}</button>
      <template v-if="state.calls.enabled">
        <button class="btn" :title="t('Appel audio')" @click="call('audio')"><Icon name="phone" :size="15" /></button>
        <button class="btn" :title="t('Appel vidéo')" @click="call('video')"><Icon name="video" :size="15" /></button>
      </template>
    </div>
  </div>
</template>
