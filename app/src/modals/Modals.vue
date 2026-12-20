<script setup>
import NewRoomModal from './NewRoomModal.vue';
import BrowseModal from './BrowseModal.vue';
import NewDmModal from './NewDmModal.vue';
import RoomSettingsModal from './RoomSettingsModal.vue';
import DiscussionModal from './DiscussionModal.vue';
import StatusModal from './StatusModal.vue';
import ShareModal from './ShareModal.vue';

defineProps({ modal: String });
const emit = defineEmits(['close']);
const MODALS = {
  newRoom: NewRoomModal,
  browse: BrowseModal,
  newDm: NewDmModal,
  roomSettings: RoomSettingsModal,
  discussion: DiscussionModal,
  status: StatusModal,
  share: ShareModal,
};
</script>

<template>
  <component :is="MODALS[modal]" v-if="MODALS[modal]" :variant="modal" @close="emit('close')" />
</template>
