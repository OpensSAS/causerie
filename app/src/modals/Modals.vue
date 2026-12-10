<script setup>
import NewRoomModal from './NewRoomModal.vue';
import BrowseModal from './BrowseModal.vue';
import NewDmModal from './NewDmModal.vue';
import RoomSettingsModal from './RoomSettingsModal.vue';

defineProps({ modal: String });
const emit = defineEmits(['close']);
const MODALS = {
  newRoom: NewRoomModal,
  newTeam: NewRoomModal,
  newTeamRoom: NewRoomModal,
  browse: BrowseModal,
  newDm: NewDmModal,
  roomSettings: RoomSettingsModal,
};
</script>

<template>
  <component :is="MODALS[modal]" v-if="MODALS[modal]" :variant="modal" @close="emit('close')" />
</template>
