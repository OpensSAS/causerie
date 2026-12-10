<script setup>
import { computed, reactive } from 'vue';
import { state, updateRoom, leaveRoom, deleteRoom, attempt, canModerate, canManage } from '../store.js';
import Modal from './Modal.vue';

const emit = defineEmits(['close']);
const room = computed(() => state.rooms[state.currentRoomId]);
const form = reactive({ name: room.value?.name ?? '', topic: room.value?.topic ?? '', readOnly: !!room.value?.readOnly });
// Conservation propre au canal (administrateurs) : '' règle générale, 0 tout garder, sinon des jours.
const retention = reactive({ mode: room.value?.retentionDays == null ? '' : room.value.retentionDays === 0 ? 'keep' : 'days',
  days: room.value?.retentionDays || 90 });
const isAdmin = state.me.role === 'admin';
const moderate = computed(() => canModerate(room.value));
const manage = computed(() => canManage(room.value));

// Un modérateur ne change que le sujet ; le propriétaire change tout.
function save() {
  const data = manage.value ? { ...form } : { topic: form.topic };
  if (isAdmin) data.retentionDays = retention.mode === '' ? -1 : retention.mode === 'keep' ? 0 : Math.max(1, Number(retention.days));
  run(() => updateRoom(room.value.id, data));
}

function toggleArchive() {
  const archived = !room.value.archived;
  const text = archived
    ? `Archiver #${room.value.name} ? Il restera consultable, mais plus personne ne pourra y écrire.`
    : `Désarchiver #${room.value.name} ? Les membres pourront de nouveau y écrire.`;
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
  if (confirm(`Quitter #${room.value.name} ?`)) run(() => leaveRoom(room.value.id));
}

function remove() {
  if (confirm(`Supprimer définitivement #${room.value.name} et tous ses messages ?`)) run(() => deleteRoom(room.value.id));
}
</script>

<template>
  <Modal v-if="room" :title="`Paramètres de #${room.name}`" @close="emit('close')">
    <p v-if="room.archived" class="notice">Ce canal est archivé.</p>
    <form v-if="moderate" class="form" @submit.prevent="save">
      <label>Nom<input v-model="form.name" maxlength="40" required :disabled="!manage" /></label>
      <label>Sujet<input v-model="form.topic" maxlength="250" /></label>
      <label v-if="manage" class="check">
        <input v-model="form.readOnly" type="checkbox" />
        <span>Canal d'annonces<small>Seuls le propriétaire et les modérateurs publient ; les autres réagissent et répondent en fil.</small></span>
      </label>
      <fieldset v-if="isAdmin" class="retention-field">
        <legend>Conservation des messages</legend>
        <select v-model="retention.mode" aria-label="Conservation des messages">
          <option value="">Règle générale (Administration → Conservation)</option>
          <option value="keep">Tout garder</option>
          <option value="days">Supprimer après…</option>
        </select>
        <label v-if="retention.mode === 'days'" class="inline">
          <input v-model="retention.days" type="number" min="1" max="36500" /> jours
        </label>
      </fieldset>
      <div class="form-actions"><button class="btn primary">Enregistrer</button></div>
    </form>
    <p v-else class="muted">Seuls le propriétaire du canal, ses modérateurs et les administrateurs peuvent le modifier.</p>
    <div class="form danger-zone">
      <button class="btn" @click="leave">Quitter le canal</button>
      <button v-if="manage" class="btn" @click="toggleArchive">{{ room.archived ? 'Désarchiver' : 'Archiver le canal' }}</button>
      <button v-if="manage" class="btn danger" @click="remove">Supprimer le canal</button>
    </div>
  </Modal>
</template>
