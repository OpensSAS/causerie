<script setup>
/** Lancer une discussion depuis le salon ouvert (ou depuis un de ses messages, alors cité). */
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, createDiscussion } from '../store.js';
import { renderMarkdown } from '../markdown.js';
import Modal from './Modal.vue';
import Avatar from '../components/Avatar.vue';
import { t } from '../i18n.js';

defineOptions({ inheritAttrs: false });
const emit = defineEmits(['close']);
const ctx = state.modalData ?? { roomId: state.currentRoomId };
const parent = computed(() => state.rooms[ctx.roomId]);
const form = reactive({ title: '', text: '' });
const members = ref([]);
const candidates = ref([]);
const search = ref('');
const error = ref('');
const busy = ref(false);

onMounted(async () => {
  const r = await api.get(`/rooms/${ctx.roomId}/members`).catch(() => ({ members: [] }));
  candidates.value = r.members.filter((m) => m.id !== state.me.id);
});
const shown = computed(() => {
  const q = search.value.trim().toLowerCase();
  return candidates.value
    .filter((u) => !q || u.displayName.toLowerCase().includes(q) || u.username.toLowerCase().includes(q))
    .slice(0, 50);
});
const quoted = computed(() => (ctx.message?.body ? renderMarkdown(ctx.message.body.slice(0, 300), state.me.username) : ''));

async function submit() {
  busy.value = true;
  try {
    await createDiscussion(ctx.roomId, {
      title: form.title, text: form.text, memberIds: members.value, messageId: ctx.message?.id,
    });
    emit('close');
  } catch (err) {
    error.value = err.message;
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <Modal :title="t('Lancer une discussion')" @close="emit('close')">
    <form class="form" @submit.prevent="submit">
      <p class="muted small"><i18n-t keypath="Une discussion est une conversation à part, rattachée à {salon}, avec ses propres membres." scope="global">
        <template #salon><strong>{{ parent?.name ?? t('ce salon') }}</strong></template></i18n-t>
        <template v-if="parent?.type === 'public'"> {{ t('Les membres du canal pourront la rejoindre.') }}</template>
        <template v-else> {{ t('Elle est privée : seules les personnes invitées la voient.') }}</template></p>
      <div v-if="ctx.message" class="quote-card static">
        <span class="quote-head">{{ ctx.message.user?.displayName ?? t('Message') }}</span>
        <span class="quote-body" v-html="quoted" />
      </div>
      <label>{{ t('Nom') }}<input v-model="form.title" autofocus required maxlength="80" :placeholder="t('ex. Choix du prestataire')" /></label>
      <label>{{ t('Premier message (facultatif)') }}<textarea v-model="form.text" rows="3" maxlength="4000" /></label>
      <fieldset>
        <legend>{{ t('Inviter ({n})', { n: members.length }) }}</legend>
        <input v-model="search" class="room-search" :placeholder="t('Chercher un membre du salon')" />
        <div class="check-list">
          <label v-for="u in shown" :key="u.id">
            <input v-model="members" type="checkbox" :value="u.id" />
            <Avatar :user="u" :size="20" /> {{ u.displayName }}
          </label>
          <p v-if="!shown.length" class="muted small">{{ t("Personne d'autre dans ce salon.") }}</p>
        </div>
      </fieldset>
      <p v-if="error" class="form-error">{{ error }}</p>
      <div class="form-actions">
        <button type="button" class="btn" @click="emit('close')">{{ t('Annuler') }}</button>
        <button class="btn primary" :disabled="busy">{{ t('Créer') }}</button>
      </div>
    </form>
  </Modal>
</template>
