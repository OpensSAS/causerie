<script setup>
import { setPanel } from '../store.js';
import Icon from './Icon.vue';
import { t } from '../i18n.js';

defineProps({ title: String });
</script>

<template>
  <header class="panel-head">
    <h3>{{ title }}</h3>
    <slot />
    <button class="icon-btn" :title="t('Fermer')" @click="setPanel(null)"><Icon name="x" /></button>
  </header>
</template>
