<script setup>
// Mes messages programmés (modifiables jusqu'à l'envoi) et mes rappels à venir.
import { ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, loadScheduled, jumpToMessage, toast } from '../store.js';
import { formatDateTime, formatSize } from '../format.js';
import { t } from '../i18n.js';
import PanelHead from './PanelHead.vue';
import WhenPicker from './WhenPicker.vue';
import Icon from './Icon.vue';

const moving = ref(null); // { kind, id }
const editing = ref(null); // { id, body }

const roomLabel = (roomId) => {
  const r = state.rooms[roomId];
  if (!r) return t('Salon quitté');
  return r.type === 'dm' ? r.name : `#${r.name}`;
};

async function act(fn) {
  await attempt(fn);
  await loadScheduled();
}

function move(at) {
  const m = moving.value;
  moving.value = null;
  if (m.kind === 'scheduled') act(() => api.patch(`/scheduled/${m.id}`, { sendAt: at }));
  else act(() => api.put(`/messages/${m.id}/reminder`, { remindAt: at }));
}

function saveEdit() {
  const e = editing.value;
  editing.value = null;
  act(() => api.patch(`/scheduled/${e.id}`, { body: e.body }));
}

async function sendNow(s) {
  await act(() => api.post(`/scheduled/${s.id}/send`));
  toast(t('Message envoyé'), 'info');
}

function cancel(s) {
  if (confirm(t('Annuler ce message programmé ? Il ne sera pas envoyé.'))) act(() => api.del(`/scheduled/${s.id}`));
}
</script>

<template>
  <PanelHead :title="t('Programmés et rappels')" />
  <div class="panel-body scheduled-panel">
    <p v-if="!state.scheduled.scheduled.length && !state.scheduled.reminders.length" class="muted">
      {{ t("Rien de prévu. Programmez un message avec l'horloge de la zone de saisie, ou demandez un rappel depuis le menu « … » d'un message.") }}
    </p>

    <h4 v-if="state.scheduled.scheduled.length">{{ t('Messages programmés') }}</h4>
    <ul class="scheduled-list">
      <li v-for="s in state.scheduled.scheduled" :key="s.id" :class="{ failed: s.error }">
        <div class="result-head">
          <strong>{{ roomLabel(s.roomId) }}</strong><span v-if="s.parentId">{{ t('dans un fil') }}</span>
          <time><Icon name="clock" :size="13" /> {{ formatDateTime(s.sendAt) }}</time>
        </div>
        <p v-if="s.error" class="form-error">{{ t('Non envoyé : {erreur}', { erreur: s.error }) }}</p>
        <form v-if="editing?.id === s.id" class="scheduled-edit" @submit.prevent="saveEdit">
          <textarea v-model="editing.body" rows="3" />
          <div class="form-actions">
            <button type="button" class="btn small" @click="editing = null">{{ t('Annuler') }}</button>
            <button class="btn small primary">{{ t('Enregistrer') }}</button>
          </div>
        </form>
        <div v-else class="result-body">{{ s.body }}</div>
        <ul v-if="s.attachments?.length" class="scheduled-files">
          <li v-for="f in s.attachments" :key="f.id"><Icon name="clip" :size="13" /> {{ f.filename }} <span class="muted">({{ formatSize(f.size) }})</span></li>
        </ul>
        <div class="row-actions">
          <button class="btn small" @click="editing = { id: s.id, body: s.body }">{{ t('Modifier') }}</button>
          <button class="btn small" @click="moving = { kind: 'scheduled', id: s.id }">{{ t("Changer l'heure") }}</button>
          <button class="btn small" @click="sendNow(s)">{{ t('Envoyer maintenant') }}</button>
          <button class="btn small danger" @click="cancel(s)">{{ t('Annuler') }}</button>
        </div>
        <WhenPicker v-if="moving?.kind === 'scheduled' && moving.id === s.id" :title="t(`Nouvelle heure d'envoi`)" @pick="move" @close="moving = null" />
      </li>
    </ul>

    <h4 v-if="state.scheduled.reminders.length">{{ t('Rappels') }}</h4>
    <ul class="scheduled-list">
      <li v-for="r in state.scheduled.reminders" :key="r.id">
        <div class="result-head">
          <strong>{{ roomLabel(r.roomId) }}</strong>
          <time><Icon name="clock" :size="13" /> {{ formatDateTime(r.remindAt) }}</time>
        </div>
        <button class="result-body link-like" @click="attempt(() => jumpToMessage({ id: r.messageId, roomId: r.roomId }))">{{ r.excerpt }}</button>
        <div class="row-actions">
          <button class="btn small" @click="moving = { kind: 'reminder', id: r.messageId }">{{ t("Changer l'heure") }}</button>
          <button class="btn small danger" @click="act(() => api.del(`/messages/${r.messageId}/reminder`))">{{ t('Supprimer') }}</button>
        </div>
        <WhenPicker v-if="moving?.kind === 'reminder' && moving.id === r.messageId" :title="t(`Nouvelle heure du rappel`)" @pick="move" @close="moving = null" />
      </li>
    </ul>
  </div>
</template>
