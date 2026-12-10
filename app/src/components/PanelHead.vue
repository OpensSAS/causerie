<script setup>
import { setPanel } from '../store.js';
import Icon from './Icon.vue';

defineProps({ title: String });
</script>

<template>
  <header class="panel-head">
    <h3>{{ title }}</h3>
    <slot />
    <button class="icon-btn" title="Fermer" @click="setPanel(null)"><Icon name="x" /></button>
  </header>
</template>
