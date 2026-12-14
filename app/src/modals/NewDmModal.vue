<script setup>
import { computed, ref } from 'vue';
import { state, openDm, attempt } from '../store.js';
import Modal from './Modal.vue';
import Avatar from '../components/Avatar.vue';
import { t } from '../i18n.js';

const MAX_OTHERS = 9; // 10 participants au plus, soi compris

const emit = defineEmits(['close']);
const filter = ref('');
const selected = ref([]); // identifiants choisis, dans l'ordre du choix
const list = computed(() => {
  const f = filter.value.toLowerCase();
  return Object.values(state.users)
    .filter((u) => u.id !== state.me.id || !selected.value.length)
    .filter((u) => !f || `${u.displayName} ${u.username}`.toLowerCase().includes(f));
});
const chosen = computed(() => selected.value.map((id) => state.users[id]).filter(Boolean));

function toggle(u) {
  const i = selected.value.indexOf(u.id);
  if (i >= 0) selected.value.splice(i, 1);
  else if (selected.value.length < MAX_OTHERS) selected.value.push(u.id);
  filter.value = '';
}

async function open() {
  if (!selected.value.length) return;
  const ids = selected.value.length === 1 ? selected.value[0] : [...selected.value];
  await attempt(() => openDm(ids));
  emit('close');
}
</script>

<template>
  <Modal :title="t('Nouveau message direct')" @close="emit('close')">
    <div v-if="chosen.length" class="chips">
      <button v-for="u in chosen" :key="u.id" class="chip" :title="t('Retirer')" @click="toggle(u)">{{ u.displayName }} ×</button>
    </div>
    <input v-model="filter" class="search-input" autofocus :placeholder="t('Chercher une ou plusieurs personnes')"
      @keydown.enter.prevent="list.length === 1 ? toggle(list[0]) : open()" />
    <ul class="browse-list pick-list">
      <li v-for="u in list" :key="u.id" :class="{ picked: selected.includes(u.id) }" @click="toggle(u)">
        <Avatar :user="u" :size="30" :online="!!u.online" />
        <span><strong>{{ u.displayName }}</strong><small>@{{ u.username }}</small></span>
        <input type="checkbox" :checked="selected.includes(u.id)" tabindex="-1" @click.stop="toggle(u)" />
      </li>
    </ul>
    <div class="form-actions dm-actions">
      <small class="muted">{{ selected.length > 1 ? t('Conversation à {n}', { n: selected.length + 1 }) : t("Jusqu'à {n} personnes", { n: MAX_OTHERS }) }}</small>
      <button class="btn primary" :disabled="!selected.length" @click="open">{{ t('Écrire') }}</button>
    </div>
  </Modal>
</template>
