<script setup>
/** Fenêtre « Définir un statut », ouverte depuis le menu de son avatar. */
import Modal from './Modal.vue';
import StatusEditor from '../components/StatusEditor.vue';
import { t } from '../i18n.js';

defineOptions({ inheritAttrs: false });
const emit = defineEmits(['close']);
</script>

<template>
  <Modal :title="t('Définir un statut')" @close="emit('close')">
    <StatusEditor @done="emit('close')" />
  </Modal>
</template>
