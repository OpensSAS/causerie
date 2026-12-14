<script setup>
import { computed, reactive } from 'vue';
import { state, updateRoom, leaveRoom, deleteRoom, attempt, canModerate, canManage } from '../store.js';
import Modal from './Modal.vue';
import { t } from '../i18n.js';

const emit = defineEmits(['close']);
const room = computed(() => state.rooms[state.currentRoomId]);
const form = reactive({ name: room.value?.name ?? '', topic: room.value?.topic ?? '', announcement: room.value?.announcement ?? '', readOnly: !!room.value?.readOnly });
// Conservation propre au canal (administrateurs) : '' règle générale, 0 tout garder, sinon des jours.
const retention = reactive({ mode: room.value?.retentionDays == null ? '' : room.value.retentionDays === 0 ? 'keep' : 'days',
  days: room.value?.retentionDays || 90 });
const isAdmin = state.me.role === 'admin';
const moderate = computed(() => canModerate(room.value));
const manage = computed(() => canManage(room.value));

// Un modérateur ne change que le sujet et l'annonce ; le propriétaire change tout.
function save() {
  const data = manage.value ? { ...form } : { topic: form.topic, announcement: form.announcement };
  if (isAdmin) data.retentionDays = retention.mode === '' ? -1 : retention.mode === 'keep' ? 0 : Math.max(1, Number(retention.days));
  run(() => updateRoom(room.value.id, data));
}

function toggleArchive() {
  const archived = !room.value.archived;
  const text = archived
    ? t('Archiver #{nom} ? Il restera consultable, mais plus personne ne pourra y écrire.', { nom: room.value.name })
    : t('Désarchiver #{nom} ? Les membres pourront de nouveau y écrire.', { nom: room.value.name });
  if (confirm(text)) run(() => updateRoom(room.value.id, { archived }));
}

async function run(fn) {
  const ok = await attempt(async () => {
    await fn();
    return true;
  });
  if (ok) emit('close');
}

function leave() {
  if (confirm(t('Quitter #{nom} ?', { nom: room.value.name }))) run(() => leaveRoom(room.value.id));
}

function remove() {
  if (confirm(t('Supprimer définitivement #{nom} et tous ses messages ?', { nom: room.value.name }))) run(() => deleteRoom(room.value.id));
}
</script>

<template>
  <Modal v-if="room" :title="t('Paramètres de #{nom}', { nom: room.name })" @close="emit('close')">
    <p v-if="room.archived" class="notice">{{ t('Ce canal est archivé.') }}</p>
    <form v-if="moderate" class="form" @submit.prevent="save">
      <label>{{ t('Nom') }}<input v-model="form.name" maxlength="40" required :disabled="!manage" /></label>
      <label>{{ t('Sujet') }}<input v-model="form.topic" maxlength="250" /></label>
      <label>{{ t('Annonce') }}
        <textarea v-model="form.announcement" maxlength="1000" rows="3" :placeholder="t('Bandeau affiché en haut du canal : consignes, liens utiles…')"></textarea>
        <small class="muted">{{ t('Visible de tous en haut du canal. Laissez vide pour ne rien afficher.') }}</small>
      </label>
      <label v-if="manage" class="check">
        <input v-model="form.readOnly" type="checkbox" />
        <span>{{ t("Canal d'annonces") }}<small>{{ t('Seuls le propriétaire et les modérateurs publient ; les autres réagissent et répondent en fil.') }}</small></span>
      </label>
      <fieldset v-if="isAdmin" class="retention-field">
        <legend>{{ t('Conservation des messages') }}</legend>
        <select v-model="retention.mode" :aria-label="t('Conservation des messages')">
          <option value="">{{ t('Règle générale (Administration → Conservation)') }}</option>
          <option value="keep">{{ t('Tout garder') }}</option>
          <option value="days">{{ t('Supprimer après…') }}</option>
        </select>
        <label v-if="retention.mode === 'days'" class="inline">
          <input v-model="retention.days" type="number" min="1" max="36500" /> {{ t('jours') }}
        </label>
      </fieldset>
      <div class="form-actions"><button class="btn primary">{{ t('Enregistrer') }}</button></div>
    </form>
    <p v-else class="muted">{{ t('Seuls le propriétaire du canal, ses modérateurs et les administrateurs peuvent le modifier.') }}</p>
    <div class="form danger-zone">
      <button class="btn" @click="leave">{{ t('Quitter le canal') }}</button>
      <button v-if="manage" class="btn" @click="toggleArchive">{{ room.archived ? t('Désarchiver') : t('Archiver le canal') }}</button>
      <button v-if="manage" class="btn danger" @click="remove">{{ t('Supprimer le canal') }}</button>
    </div>
  </Modal>
</template>
