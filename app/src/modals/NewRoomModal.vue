<script setup>
import { computed, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, createRoom } from '../store.js';
import Modal from './Modal.vue';
import Avatar from '../components/Avatar.vue';
import Icon from '../components/Icon.vue';
import { t } from '../i18n.js';

defineOptions({ inheritAttrs: false });
const emit = defineEmits(['close']);
const form = reactive({ name: '', topic: '', type: 'public' });
const members = ref([]);
// Équipes invitées dès la création : leurs membres entrent dans le canal et suivront l'équipe.
const teams = ref([]);
const error = ref('');
const others = computed(() => Object.values(state.users).filter((u) => u.id !== state.me.id));

async function submit() {
  try {
    const room = await createRoom({ ...form, memberIds: members.value });
    for (const teamId of teams.value) await api.post(`/rooms/${room.id}/teams`, { teamId });
    emit('close');
  } catch (err) {
    error.value = err.message;
  }
}
</script>

<template>
  <Modal :title="t('Créer un canal')" @close="emit('close')">
    <form class="form" @submit.prevent="submit">
      <label>{{ t('Nom') }}<input v-model="form.name" autofocus :placeholder="t('ex. projet-alpha')" required maxlength="40" /></label>
      <label>{{ t('Sujet (facultatif)') }}<input v-model="form.topic" maxlength="250" /></label>
      <div class="radio-row">
        <label><input v-model="form.type" type="radio" value="public" /> <Icon name="hash" :size="16" /> {{ t('Public') }} <small>{{ t('visible et ouvert à tous') }}</small></label>
        <label><input v-model="form.type" type="radio" value="private" /> <Icon name="lock" :size="16" /> {{ t('Privé') }} <small>{{ t('sur invitation') }}</small></label>
      </div>
      <fieldset v-if="state.teams.length">
        <legend>{{ t('Inviter des équipes') }}</legend>
        <div class="check-list">
          <label v-for="team in state.teams" :key="team.id">
            <input v-model="teams" type="checkbox" :value="team.id" />
            <Icon name="team" :size="18" /> {{ team.name }} <small class="muted">{{ t('{n} membre | {n} membres', team.memberCount) }}</small>
          </label>
        </div>
      </fieldset>
      <fieldset>
        <legend>{{ t('Inviter des personnes') }}</legend>
        <div class="check-list">
          <label v-for="u in others" :key="u.id">
            <input v-model="members" type="checkbox" :value="u.id" />
            <Avatar :user="u" :size="20" /> {{ u.displayName }}
          </label>
        </div>
      </fieldset>
      <p v-if="error" class="form-error">{{ error }}</p>
      <div class="form-actions">
        <button type="button" class="btn" @click="emit('close')">{{ t('Annuler') }}</button>
        <button class="btn primary">{{ t('Créer') }}</button>
      </div>
    </form>
  </Modal>
</template>
