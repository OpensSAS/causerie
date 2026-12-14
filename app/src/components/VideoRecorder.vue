<script setup>
/** Message vidéo : aperçu de la caméra, enregistrement, relecture, puis envoi. */
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { openStream, stopStream, record, mediaError, clock } from '../recorder.js';
import Icon from './Icon.vue';
import { t } from '../i18n.js';

const emit = defineEmits(['done', 'close']);
const live = ref(null);
const stream = ref(null);
const error = ref('');
const recorder = ref(null);
const elapsed = ref(0);
const result = ref(null); // { file, url }
let timer = null;

onMounted(async () => {
  try {
    stream.value = await openStream('video');
    live.value.srcObject = stream.value;
  } catch (e) {
    error.value = mediaError(e, 'video');
  }
});

function start() {
  result.value && URL.revokeObjectURL(result.value.url);
  result.value = null;
  live.value.srcObject = stream.value;
  recorder.value = record(stream.value, 'video');
  elapsed.value = 0;
  timer = setInterval(() => (elapsed.value = (Date.now() - recorder.value.started) / 1000), 250);
}

async function stop() {
  clearInterval(timer);
  const file = await recorder.value.stop();
  recorder.value = null;
  result.value = { file, url: URL.createObjectURL(file) };
}

function send() {
  emit('done', result.value.file);
  emit('close');
}

onBeforeUnmount(() => {
  clearInterval(timer);
  recorder.value?.cancel();
  stopStream(stream.value);
  result.value && URL.revokeObjectURL(result.value.url);
});
</script>

<template>
  <div class="video-recorder popover" role="dialog" :aria-label="t('Message vidéo')" @keydown.esc="emit('close')">
    <header>
      <strong>{{ t('Message vidéo') }}</strong>
      <button class="icon-btn small" :title="t('Annuler')" @click="emit('close')"><Icon name="x" :size="16" /></button>
    </header>
    <p v-if="error" class="form-error">{{ error }}</p>
    <template v-else>
      <video v-show="!result" ref="live" class="video-frame mirror" autoplay muted playsinline />
      <video v-if="result" :src="result.url" class="video-frame" controls autoplay playsinline />
      <div class="video-actions">
        <span v-if="recorder" class="rec-dot">{{ clock(elapsed) }}</span>
        <button v-if="recorder" class="btn danger" @click="stop"><Icon name="stop" :size="16" /> {{ t('Arrêter') }}</button>
        <template v-else-if="result">
          <button class="btn" @click="start"><Icon name="video" :size="16" /> {{ t('Recommencer') }}</button>
          <button class="btn primary" @click="send"><Icon name="send" :size="16" /> {{ t('Envoyer') }}</button>
        </template>
        <button v-else class="btn primary" :disabled="!stream" @click="start"><Icon name="video" :size="16" /> {{ t('Enregistrer la vidéo') }}</button>
      </div>
    </template>
  </div>
</template>
