<script setup>
import { computed, ref, watch } from 'vue';
import { absolute } from '../api.js';
import { avatarColor } from '../format.js';
import { t } from '../i18n.js';

const props = defineProps({
  user: Object,
  size: { type: Number, default: 36 },
  /** Afficher la pastille de présence : connecté ou non. */
  online: { type: Boolean, default: undefined },
});

const LABELS = { online: t('En ligne'), away: t('Absent'), busy: t('Occupé'), offline: t('Hors ligne') };

const initials = computed(() => {
  const name = props.user?.displayName || props.user?.username || '?';
  return name.split(/\s+/).map((w) => w[0]).join('').slice(0, 2).toUpperCase();
});
const color = computed(() => avatarColor(props.user?.id));
const broken = ref(false);
const src = computed(() => (props.user?.avatarUrl && !broken.value ? absolute(props.user.avatarUrl) : null));
watch(() => props.user?.avatarUrl, () => (broken.value = false));
// Présence affichée : le statut choisi (occupé, absent) seulement si la personne est connectée.
const presence = computed(() => {
  if (props.online === undefined) return null;
  if (!props.online) return 'offline';
  const p = props.user?.presence;
  return p && p !== 'offline' ? p : 'online';
});
</script>

<template>
  <span class="avatar" :class="{ 'has-image': src }"
    :style="{ width: `${size}px`, height: `${size}px`, background: src ? 'transparent' : color, fontSize: `${size * 0.4}px` }" aria-hidden="true">
    <img v-if="src" :src="src" alt="" loading="lazy" @error="broken = true" />
    <template v-else>{{ initials }}</template>
    <span v-if="presence" class="presence" :class="presence" :title="LABELS[presence]" />
  </span>
</template>
