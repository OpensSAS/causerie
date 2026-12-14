<script setup>
// Liste de messages cliquables (recherche, épingles, mis de côté) : un clic mène au message.
import { state, jumpToMessage, attempt } from '../store.js';
import { renderMarkdown } from '../markdown.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

defineProps({ messages: Array, showRoom: { type: Boolean, default: true } });

const where = (m) => {
  const room = state.rooms[m.roomId];
  return (room ? (room.type === 'dm' ? room.name : `#${room.name}`) : '') + (m.parentId ? ` · ${t('fil')}` : '');
};
const excerpt = (m) => (m.body ? renderMarkdown(m.body, state.me.username) : `📎 ${m.attachments.map((a) => a.filename).join(', ')}`);
</script>

<template>
  <ul class="search-results">
    <li v-for="m in messages" :key="m.id">
      <button @click="attempt(() => jumpToMessage(m))">
        <div class="result-head">
          <strong>{{ m.user?.displayName ?? '?' }}</strong>
          <span v-if="showRoom">{{ where(m) }}</span>
          <time>{{ formatDateTime(m.createdAt) }}</time>
        </div>
        <div class="result-body" v-html="excerpt(m)" />
      </button>
    </li>
  </ul>
</template>
