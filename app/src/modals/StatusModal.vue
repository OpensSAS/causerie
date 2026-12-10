<script setup>
/** Fenêtre « Définir un statut », ouverte depuis le menu de son avatar. */
import Modal from './Modal.vue';
import StatusEditor from '../components/StatusEditor.vue';

defineOptions({ inheritAttrs: false });
const emit = defineEmits(['close']);
</script>

<template>
  <Modal title="Définir un statut" @close="emit('close')">
    <StatusEditor @done="emit('close')" />
  </Modal>
</template>
