<script setup>
import NewRoomModal from './NewRoomModal.vue';
import BrowseModal from './BrowseModal.vue';
import NewDmModal from './NewDmModal.vue';
import RoomSettingsModal from './RoomSettingsModal.vue';
import DiscussionModal from './DiscussionModal.vue';
import StatusModal from './StatusModal.vue';

defineProps({ modal: String });
const emit = defineEmits(['close']);
const MODALS = {
  newRoom: NewRoomModal,
  newTeam: NewRoomModal,
  newTeamRoom: NewRoomModal,
  browse: BrowseModal,
  newDm: NewDmModal,
  roomSettings: RoomSettingsModal,
  discussion: DiscussionModal,
  status: StatusModal,
};
</script>

<template>
  <component :is="MODALS[modal]" v-if="MODALS[modal]" :variant="modal" @close="emit('close')" />
</template>
