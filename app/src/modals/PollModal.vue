<script setup>
import { computed, reactive, ref } from 'vue';
import { attempt, createPoll } from '../store.js';
import Modal from './Modal.vue';
import Icon from '../components/Icon.vue';
import { t } from '../i18n.js';

const props = defineProps({ roomId: Number, parentId: { type: Number, default: null } });
const emit = defineEmits(['close']);

const form = reactive({ question: '', options: ['', ''], multiple: false, anonymous: false });
const busy = ref(false);
const filled = computed(() => form.options.map((o) => o.trim()).filter(Boolean));

// Une case vide apparaît toujours en bas tant qu'on n'a pas atteint 20 choix.
function onOption(i, v) {
  form.options[i] = v;
  if (i === form.options.length - 1 && v.trim() && form.options.length < 20) form.options.push('');
}

async function submit() {
  busy.value = true;
  const ok = await attempt(async () => {
    await createPoll(props.roomId, props.parentId, {
      question: form.question, options: filled.value, multiple: form.multiple, anonymous: form.anonymous,
    });
    return true;
  });
  busy.value = false;
  if (ok) emit('close');
}
</script>

<template>
  <Modal :title="t('Nouveau sondage')" @close="emit('close')">
    <form class="form poll-form" @submit.prevent="submit">
      <label>
        {{ t('Question') }}
        <input v-model="form.question" maxlength="500" :placeholder="t('Ex. Quel jour pour la réunion ?')" required autofocus />
      </label>
      <div class="poll-options-edit">
        <span>{{ t('Choix') }}</span>
        <div v-for="(o, i) in form.options" :key="i" class="poll-option-edit">
          <input :value="o" maxlength="200" :placeholder="t('Choix {n}', { n: i + 1 })" @input="onOption(i, $event.target.value)" />
          <button v-if="form.options.length > 2" type="button" class="icon-btn small" :title="t('Retirer ce choix')"
            @click="form.options.splice(i, 1)"><Icon name="x" :size="14" /></button>
        </div>
      </div>
      <label class="check"><input v-model="form.multiple" type="checkbox" /> {{ t('Plusieurs choix possibles') }}</label>
      <label class="check"><input v-model="form.anonymous" type="checkbox" /> {{ t('Vote anonyme (seuls les totaux sont visibles)') }}</label>
      <div class="form-actions">
        <button type="button" class="btn" @click="emit('close')">{{ t('Annuler') }}</button>
        <button class="btn primary" :disabled="busy || filled.length < 2 || !form.question.trim()">{{ t('Publier le sondage') }}</button>
      </div>
    </form>
  </Modal>
</template>
