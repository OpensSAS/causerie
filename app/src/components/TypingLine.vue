<script setup>
import { computed } from 'vue';
import { state } from '../store.js';

const props = defineProps({ roomId: Number, parentId: { type: Number, default: null } });

const names = computed(() =>
  Object.entries(state.typing[`${props.roomId}:${props.parentId ?? ''}`] || {})
    .filter(([id]) => Number(id) !== state.me.id)
    .map(([, v]) => v.name),
);
const text = computed(() => {
  const n = names.value;
  if (n.length === 1) return `${n[0]} écrit…`;
  if (n.length === 2) return `${n[0]} et ${n[1]} écrivent…`;
  return 'Plusieurs personnes écrivent…';
});
</script>

<template>
  <div class="typing-line">
    <template v-if="names.length">
      <span class="typing-dots"><i /><i /><i /></span>
      {{ text }}
    </template>
  </div>
</template>
