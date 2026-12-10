<script setup>
import { computed, reactive, ref } from 'vue';
import { state, createRoom } from '../store.js';
import Modal from './Modal.vue';
import Avatar from '../components/Avatar.vue';
import Icon from '../components/Icon.vue';

/** newRoom : canal ; newTeam : équipe ; newTeamRoom : canal dans l'équipe ouverte. */
const props = defineProps({ variant: { type: String, default: 'newRoom' } });
defineOptions({ inheritAttrs: false });
const emit = defineEmits(['close']);
const form = reactive({ name: '', topic: '', type: 'public', autoJoin: false });
const team = computed(() => (props.variant === 'newTeamRoom' ? state.rooms[state.currentRoomId] : null));
const canAuto = computed(() => team.value && (team.value.role === 'owner' || state.me.role === 'admin'));
const title = computed(() => (props.variant === 'newTeam' ? 'Créer une équipe' : team.value ? `Nouveau canal dans ${team.value.name}` : 'Créer un canal'));
const members = ref([]);
const error = ref('');
const others = computed(() => Object.values(state.users).filter((u) => u.id !== state.me.id));

async function submit() {
  try {
    await createRoom({
      ...form, memberIds: members.value,
      team: props.variant === 'newTeam',
      teamId: team.value?.id,
      autoJoin: !!(canAuto.value && form.autoJoin),
    });
    emit('close');
  } catch (err) {
    error.value = err.message;
  }
}
</script>

<template>
  <Modal :title="title" @close="emit('close')">
    <form class="form" @submit.prevent="submit">
      <label>Nom<input v-model="form.name" autofocus placeholder="ex. projet-alpha" required maxlength="40" /></label>
      <label>Sujet (facultatif)<input v-model="form.topic" maxlength="250" /></label>
      <div class="radio-row">
        <label><input v-model="form.type" type="radio" value="public" /> <Icon name="hash" :size="16" /> Public <small>visible et ouvert à tous</small></label>
        <label><input v-model="form.type" type="radio" value="private" /> <Icon name="lock" :size="16" /> Privé <small>sur invitation</small></label>
      </div>
      <p v-if="variant === 'newTeam'" class="muted small">Une équipe a son canal principal et peut réunir d'autres canaux ;
        qui rejoint l'équipe rejoint aussi ses canaux « automatiques ».</p>
      <label v-if="canAuto" class="check"><input v-model="form.autoJoin" type="checkbox" />
        Tous les membres de l'équipe rejoignent ce canal</label>
      <fieldset v-if="!(canAuto && form.autoJoin)">
        <legend>Inviter</legend>
        <div class="check-list">
          <label v-for="u in others" :key="u.id">
            <input v-model="members" type="checkbox" :value="u.id" />
            <Avatar :user="u" :size="20" /> {{ u.displayName }}
          </label>
        </div>
      </fieldset>
      <p v-if="error" class="form-error">{{ error }}</p>
      <div class="form-actions">
        <button type="button" class="btn" @click="emit('close')">Annuler</button>
        <button class="btn primary">Créer</button>
      </div>
    </form>
  </Modal>
</template>
