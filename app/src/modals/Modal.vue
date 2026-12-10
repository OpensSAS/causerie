<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue';
import Icon from '../components/Icon.vue';

defineProps({ title: String, wide: Boolean });
const emit = defineEmits(['close']);
const box = ref(null);

const onKey = (e) => e.key === 'Escape' && emit('close');
onMounted(() => {
  window.addEventListener('keydown', onKey);
  box.value?.querySelector('[autofocus]')?.focus();
});
onBeforeUnmount(() => window.removeEventListener('keydown', onKey));
</script>

<template>
  <div class="modal-backdrop" @mousedown="emit('close')">
    <div ref="box" class="modal" :class="{ wide }" role="dialog" aria-modal="true" @mousedown.stop>
      <header>
        <h2>{{ title }}</h2>
        <button class="icon-btn" title="Fermer" @click="emit('close')"><Icon name="x" /></button>
      </header>
      <div class="modal-body"><slot /></div>
    </div>
  </div>
</template>
