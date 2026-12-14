<script setup>
import { computed } from 'vue';
import { state, followedThreads, openFollowedThread, attempt } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';
import PanelHead from './PanelHead.vue';

const threads = computed(() => followedThreads());
const roomLabel = (t) => {
  const r = state.rooms[t.roomId];
  if (!r) return '';
  return r.type === 'dm' ? r.name : `#${r.name}`;
};
const excerpt = (m) => m.body || (m.attachments?.length ? `📎 ${t('Fichier joint')}` : '');
</script>

<template>
  <PanelHead :title="t('Fils suivis')" />
  <div class="panel-body">
    <p v-if="!threads.length" class="muted">
      {{ t("Vous suivez un fil quand vous l'avez lancé, que vous y répondez ou qu'on vous y mentionne.") }}
    </p>
    <ul class="search-results thread-list">
      <li v-for="th in threads" :key="th.rootId">
        <button :class="{ unread: th.unread > 0 }" @click="attempt(() => openFollowedThread(th))">
          <div class="result-head">
            <strong>{{ th.root.user?.displayName ?? t('Utilisateur supprimé') }}</strong>
            <span>{{ roomLabel(th) }}</span>
            <time>{{ formatDateTime(th.root.thread?.lastAt ?? th.root.createdAt) }}</time>
          </div>
          <div class="result-body">{{ excerpt(th.root) }}</div>
          <div class="thread-meta">
            {{ t('{n} réponse | {n} réponses', th.root.thread?.count ?? 0) }}
            <span v-if="th.mentions > 0" class="badge mention">@{{ th.mentions }}</span>
            <span v-else-if="th.unread > 0" class="badge">{{ t('{n} non lue | {n} non lues', th.unread) }}</span>
          </div>
        </button>
      </li>
    </ul>
  </div>
</template>
