<script setup>
// Affichage d'un sondage dans un message : barres de résultats, vote, clôture.
import { computed, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, attempt, votePoll, closePoll } from '../store.js';
import Icon from './Icon.vue';
import { t } from '../i18n.js';

const props = defineProps({ message: Object, canModerate: Boolean });
const poll = computed(() => props.message.poll);
const mineIds = ref([]);

// Sondage nominatif : mes votes se lisent dans la liste des votants.
// Anonyme : le serveur seul les connaît ; on les lui demande.
watch(() => props.message.id, async () => {
  if (poll.value.anonymous) {
    const r = await api.get(`/messages/${props.message.id}/vote`).catch(() => null);
    if (r) mineIds.value = r.myVotes;
  }
}, { immediate: true });
const mine = computed(() => (poll.value.anonymous
  ? mineIds.value
  : poll.value.options.filter((o) => o.userIds?.includes(state.me.id)).map((o) => o.id)));

const total = computed(() => poll.value.options.reduce((n, o) => n + o.count, 0));
const closed = computed(() => !!poll.value.closedAt);
const canClose = computed(() => props.message.user?.id === state.me.id || props.canModerate);
const pct = (o) => (total.value ? Math.round((o.count * 100) / total.value) : 0);
const names = (o) => (o.userIds ?? []).map((id) => state.users[id]?.displayName ?? '?').join(', ');

async function toggle(o) {
  if (closed.value) return;
  let next;
  if (poll.value.multiple) next = mine.value.includes(o.id) ? mine.value.filter((x) => x !== o.id) : [...mine.value, o.id];
  else next = mine.value.includes(o.id) ? [] : [o.id];
  const votes = await attempt(() => votePoll(props.message.id, next));
  if (votes) mineIds.value = votes;
}
</script>

<template>
  <div class="poll" :class="{ closed }">
    <div class="poll-meta">
      <Icon name="poll" :size="14" />
      {{ poll.multiple ? t('Plusieurs choix') : t('Un seul choix') }} · {{ poll.anonymous ? t('anonyme') : t('votes visibles') }}
      <strong v-if="closed"> · {{ t('clos') }}</strong>
    </div>
    <button v-for="o in poll.options" :key="o.id" class="poll-option" :class="{ chosen: mine.includes(o.id) }"
      :disabled="closed" :title="poll.anonymous ? '' : names(o)" @click="toggle(o)">
      <span class="poll-bar" :style="{ width: pct(o) + '%' }" />
      <span class="poll-check"><Icon v-if="mine.includes(o.id)" name="check" :size="14" /></span>
      <span class="poll-label">{{ o.label }}</span>
      <span class="poll-count">{{ t('{votes} · {pct} %', { votes: o.count, pct: pct(o) }) }}</span>
    </button>
    <div class="poll-foot">
      <span>{{ t('{n} participant | {n} participants', poll.voterCount) }}</span>
      <button v-if="canClose" class="link" @click="attempt(() => closePoll(message.id, !closed))">
        {{ closed ? t('Rouvrir le sondage') : t('Clore le sondage') }}
      </button>
    </div>
  </div>
</template>
