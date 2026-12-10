<script setup>
// Carte d'aperçu sous un message : titre, description, image de la page liée.
import { ref, watch } from 'vue';
import { absolute } from '../api.js';
import { fetchPreview } from '../store.js';

const props = defineProps({ url: String });
const preview = ref(null);
const imageOk = ref(true);

watch(
  () => props.url,
  async (url) => {
    preview.value = null;
    imageOk.value = true;
    const p = await fetchPreview(url);
    if (url === props.url) preview.value = p;
  },
  { immediate: true },
);
</script>

<template>
  <a v-if="preview" class="link-preview" :href="preview.url" target="_blank" rel="noopener noreferrer">
    <span class="lp-text">
      <small v-if="preview.site">{{ preview.site }}</small>
      <strong v-if="preview.title">{{ preview.title }}</strong>
      <span v-if="preview.description" class="lp-desc">{{ preview.description }}</span>
    </span>
    <img v-if="preview.image && imageOk" :src="absolute(preview.image)" alt="" loading="lazy" @error="imageOk = false" />
  </a>
</template>
