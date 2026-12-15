<script setup>
import { state } from '../store.js';
import ThreadPanel from './ThreadPanel.vue';
import MembersPanel from './MembersPanel.vue';
import SearchPanel from './SearchPanel.vue';
import ThreadsPanel from './ThreadsPanel.vue';
import MarkedPanel from './MarkedPanel.vue';
import FilesPanel from './FilesPanel.vue';
import ScheduledPanel from './ScheduledPanel.vue';
import DiscussionsPanel from './DiscussionsPanel.vue';

const emit = defineEmits(['modal']);
</script>

<template>
  <aside v-if="state.panel" class="side-panel">
    <ThreadPanel v-if="state.panel.type === 'thread'" :key="state.panel.id" :root-id="state.panel.id" />
    <MembersPanel v-else-if="state.panel.type === 'members'" />
    <DiscussionsPanel v-else-if="state.panel.type === 'discussions'" :key="state.currentRoomId" />
    <FilesPanel v-else-if="state.panel.type === 'files'" />
    <MarkedPanel v-else-if="state.panel.type === 'pinned' || state.panel.type === 'saved'" :key="state.panel.type" :kind="state.panel.type" />
    <ThreadsPanel v-else-if="state.panel.type === 'threads'" />
    <ScheduledPanel v-else-if="state.panel.type === 'scheduled'" />
    <SearchPanel v-else-if="state.panel.type === 'search'" :key="state.panel.nonce ?? 0" :room-id="state.panel.roomId" :query="state.panel.query" />
  </aside>
</template>
