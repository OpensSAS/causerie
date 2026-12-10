<script setup>
import { computed } from 'vue';
import { state, setPanel, postBlockedReason, setFavorite, attempt, openRoom, joinRoom, openProfile, startCall, can } from '../store.js';
import { roomIcon } from '../format.js';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';
import MessageList from './MessageList.vue';
import Composer from './Composer.vue';
import TypingLine from './TypingLine.vue';
import HomeView from './HomeView.vue';
import DirectoryView from './DirectoryView.vue';

const emit = defineEmits(['modal', 'menu']);

const room = computed(() => state.rooms[state.currentRoomId]);
const peer = computed(() => (room.value?.dmUser ? state.users[room.value.dmUser.id] ?? room.value.dmUser : null));
const LABELS = { online: 'En ligne', away: 'Absent', busy: 'Occupé', offline: 'Hors ligne' };
const peerLine = computed(() => {
  const p = peer.value;
  if (!p) return '';
  const presence = p.online ? LABELS[p.presence] ?? 'En ligne' : 'Hors ligne';
  return [presence, p.statusText, `@${p.username}`].filter(Boolean).join(' · ');
});
const isGroup = computed(() => room.value?.type === 'dm' && (room.value.dmUsers?.length ?? 0) > 1);
const lastOwnMessageId = computed(() => {
  const items = state.messages[state.currentRoomId]?.items;
  if (!items) return null;
  for (let i = items.length - 1; i >= 0; i--) if (items[i].user?.id === state.me.id) return items[i].id;
  return null;
});

const togglePanel = (type, extra = {}) => setPanel(state.panel?.type === type ? null : { type, ...extra });
const blocked = computed(() => postBlockedReason(room.value));
/** Discussion : revenir au salon d'origine (le rejoindre s'il est public et pas encore rejoint). */
async function openParent() {
  const id = room.value.parentId;
  if (state.rooms[id]) return openRoom(id);
  await attempt(() => joinRoom(id));
}
</script>

<template>
  <DirectoryView v-if="state.directory" @menu="emit('menu')" />
  <HomeView v-else-if="!room" @menu="emit('menu')" @modal="emit('modal', $event)" />
  <main v-else class="room">
    <header class="room-head">
      <button class="icon-btn mobile-only" @click="emit('menu')"><Icon name="menu" /></button>
      <div class="room-title">
        <button v-if="peer" class="avatar-btn" :aria-label="`Profil de ${peer.displayName}`" @click="openProfile(peer.id, $event)">
          <Avatar :user="peer" :size="28" :online="!!peer.online" />
        </button>
        <Icon v-else :name="isGroup ? 'users' : roomIcon(room)" :size="20" />
        <div>
          <h2>{{ room.name }}</h2>
          <small v-if="peer">{{ peerLine }}</small>
          <small v-else-if="isGroup">{{ room.memberCount }} participants</small>
          <small v-else-if="room.parentId" class="team-crumb">
            <button class="link" @click="openParent"><Icon :name="room.parentName && !state.rooms[room.parentId]?.dmUser ? 'hash' : 'users'" :size="12" /> {{ room.parentName ?? 'Salon d’origine' }}</button>
            <template v-if="room.topic"> · {{ room.topic }}</template>
          </small>
          <small v-else-if="room.teamId" class="team-crumb">
            <button class="link" @click="state.rooms[room.teamId] ? openRoom(room.teamId) : null"><Icon name="team" :size="12" /> {{ room.teamName }}</button>
            <template v-if="room.topic"> · {{ room.topic }}</template>
          </small>
          <small v-else-if="room.topic" :title="room.topic">{{ room.topic }}</small>
        </div>
        <div class="room-badges">
          <span v-if="room.readOnly" class="room-badge" title="Seuls les modérateurs publient">Annonces</span>
          <span v-if="room.archived" class="room-badge archived" title="Plus personne n'y écrit">Archivé</span>
        </div>
      </div>
      <div class="room-tools">
        <button class="icon-btn" :class="{ on: room.favorite }" :title="room.favorite ? 'Retirer des favoris' : 'Ajouter aux favoris'"
          :aria-pressed="!!room.favorite" @click="attempt(() => setFavorite(room.id, !room.favorite))">
          <Icon name="star" :class="{ filled: room.favorite }" />
        </button>
        <button v-if="room.isTeam" class="icon-btn" :class="{ active: state.panel?.type === 'team' }" title="Canaux de l'équipe" @click="togglePanel('team')">
          <Icon name="hash" /> <span class="count">Canaux</span>
        </button>
        <template v-if="state.calls.enabled && !blocked">
          <button class="icon-btn" title="Lancer un appel audio" @click="attempt(() => startCall(room.id, 'audio'))"><Icon name="phone" /></button>
          <button class="icon-btn" title="Lancer un appel vidéo" @click="attempt(() => startCall(room.id, 'video'))"><Icon name="video" /></button>
        </template>
        <button v-if="!room.parentId && state.me.role !== 'guest' && can('create-discussion')" class="icon-btn" :class="{ active: state.panel?.type === 'discussions' }" title="Discussions" @click="togglePanel('discussions')">
          <Icon name="discussion" />
        </button>
        <button v-if="room.type !== 'dm' || isGroup || room.parentId" class="icon-btn" :class="{ active: state.panel?.type === 'members' }" title="Membres" @click="togglePanel('members')">
          <Icon name="users" /> <span class="count">{{ room.memberCount }}</span>
        </button>
        <button class="icon-btn" :class="{ active: state.panel?.type === 'files' }" title="Fichiers partagés" @click="togglePanel('files')">
          <Icon name="file" />
        </button>
        <button class="icon-btn" :class="{ active: state.panel?.type === 'pinned' }" title="Messages épinglés" @click="togglePanel('pinned')">
          <Icon name="pin" />
        </button>
        <button class="icon-btn" :class="{ active: state.panel?.type === 'search' }" title="Rechercher" @click="togglePanel('search', { roomId: room.id })">
          <Icon name="search" />
        </button>
        <button v-if="room.type !== 'dm'" class="icon-btn" title="Paramètres du canal" @click="emit('modal', 'roomSettings')">
          <Icon name="settings" />
        </button>
      </div>
    </header>
    <MessageList :key="room.id" :room="room" />
    <TypingLine :room-id="room.id" />
    <p v-if="blocked" class="composer-blocked">{{ blocked }}</p>
    <Composer v-else :room-id="room.id" :placeholder="room.type === 'dm' ? `Message à ${room.name}` : `Message dans #${room.name}`"
      :last-own-message-id="lastOwnMessageId" />
  </main>
</template>
