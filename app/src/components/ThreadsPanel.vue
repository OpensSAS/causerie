<script setup>
import { computed } from 'vue';
import { state, followedThreads, openFollowedThread, attempt } from '../store.js';
import { formatDateTime } from '../format.js';
import PanelHead from './PanelHead.vue';

const threads = computed(() => followedThreads());
const roomLabel = (t) => {
  const r = state.rooms[t.roomId];
  if (!r) return '';
  return r.type === 'dm' ? r.name : `#${r.name}`;
};
const excerpt = (m) => m.body || (m.attachments?.length ? '📎 Fichier joint' : '');
</script>

<template>
  <PanelHead title="Fils suivis" />
  <div class="panel-body">
    <p v-if="!threads.length" class="muted">
      Vous suivez un fil quand vous l'avez lancé, que vous y répondez ou qu'on vous y mentionne.
    </p>
    <ul class="search-results thread-list">
      <li v-for="t in threads" :key="t.rootId">
        <button :class="{ unread: t.unread > 0 }" @click="attempt(() => openFollowedThread(t))">
          <div class="result-head">
            <strong>{{ t.root.user?.displayName ?? 'Utilisateur supprimé' }}</strong>
            <span>{{ roomLabel(t) }}</span>
            <time>{{ formatDateTime(t.root.thread?.lastAt ?? t.root.createdAt) }}</time>
          </div>
          <div class="result-body">{{ excerpt(t.root) }}</div>
          <div class="thread-meta">
            {{ t.root.thread?.count ?? 0 }} réponse{{ (t.root.thread?.count ?? 0) > 1 ? 's' : '' }}
            <span v-if="t.mentions > 0" class="badge mention">@{{ t.mentions }}</span>
            <span v-else-if="t.unread > 0" class="badge">{{ t.unread }} non lue{{ t.unread > 1 ? 's' : '' }}</span>
          </div>
        </button>
      </li>
    </ul>
  </div>
</template>
