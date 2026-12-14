<script setup>
import { computed, nextTick, ref, watch } from 'vue';
import { state, canModerate, setFollowing, attempt, postBlockedReason } from '../store.js';
import { t } from '../i18n.js';
import Icon from './Icon.vue';
import PanelHead from './PanelHead.vue';
import Message from './Message.vue';
import Composer from './Composer.vue';
import TypingLine from './TypingLine.vue';

const props = defineProps({ rootId: Number });

const scroller = ref(null);
const thread = computed(() => state.threads[props.rootId]);
const room = computed(() => (thread.value ? state.rooms[thread.value.root.roomId] : null));
const count = computed(() => thread.value?.replies.length ?? 0);
const moderate = computed(() => canModerate(room.value));
const lastOwn = computed(() => [...(thread.value?.replies ?? [])].reverse().find((m) => m.user?.id === state.me.id)?.id ?? null);
const compact = (i) => {
  const r = thread.value.replies;
  return i > 0 && r[i - 1].user?.id === r[i].user?.id && r[i].createdAt - r[i - 1].createdAt < 300000;
};

watch([count, thread], async () => {
  await nextTick();
  if (scroller.value) scroller.value.scrollTop = scroller.value.scrollHeight;
}, { immediate: true });
const threadBlocked = computed(() => postBlockedReason(state.rooms[thread.value?.root.roomId], true));
</script>

<template>
  <PanelHead :title="t('Fil de discussion')">
    <button v-if="thread" class="icon-btn" :class="{ on: thread.following }"
      :title="thread.following ? t('Ne plus suivre ce fil') : t('Suivre ce fil')"
      @click="attempt(() => setFollowing(rootId, !thread.following))">
      <Icon name="bell" />
    </button>
  </PanelHead>
  <div v-if="!thread" class="loading">{{ t('Chargement…') }}</div>
  <template v-else>
    <div ref="scroller" class="thread-scroll">
      <Message :message="thread.root" in-thread :can-moderate="moderate" />
      <div class="thread-count">{{ t('{n} réponse | {n} réponses', count) }}</div>
      <Message v-for="(m, i) in thread.replies" :key="m.id" :message="m" in-thread :compact="compact(i)" :can-moderate="moderate" />
    </div>
    <TypingLine :room-id="thread.root.roomId" :parent-id="rootId" />
    <p v-if="threadBlocked" class="composer-blocked">{{ threadBlocked }}</p>
    <Composer v-else :room-id="thread.root.roomId" :parent-id="rootId" :placeholder="t('Répondre dans le fil')" :last-own-message-id="lastOwn" />
  </template>
</template>
