<script setup>
/** Un emoji : caractère Unicode, ou image d'un emoji personnalisé (« :nom: »). */
import { computed } from 'vue';
import { customEmoji, customName } from '../custom-emoji.js';

const props = defineProps({ value: String });
const name = computed(() => customName(props.value));
</script>

<template>
  <img v-if="name" class="custom-emoji" :src="customEmoji[name]" :alt="value" :title="value" />
  <span v-else>{{ value }}</span>
</template>
