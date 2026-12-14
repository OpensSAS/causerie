<script setup>
import { computed, onBeforeUnmount, onMounted, onUpdated, ref } from 'vue';
import { state, loadOlder, loadNewer, loadLatest, canModerate } from '../store.js';
import { formatDay } from '../format.js';
import Message from './Message.vue';
import { t } from '../i18n.js';

const props = defineProps({ room: Object });

const GROUP_MS = 5 * 60 * 1000;
const el = ref(null);
const st = { atBottom: true, firstId: null, lastId: null, height: 0, positioned: false, highlighted: null };

const data = computed(() => state.messages[props.room.id]);
const moderate = computed(() => canModerate(props.room));

/** Accusés de lecture sous le dernier message : qui l'a vu (hors auteur et soi). */
const seen = computed(() => {
  const last = data.value?.items?.at(-1);
  const receipts = state.receipts[props.room.id];
  if (!last || !receipts || data.value.hasNewer) return null;
  const names = Object.entries(receipts)
    .filter(([u, seenId]) => seenId >= last.id && +u !== last.user?.id && +u !== state.me.id)
    .map(([u]) => state.users[u]?.displayName)
    .filter(Boolean);
  if (!names.length) return null;
  const others = (props.room.memberCount ?? 0) - 1;
  let text;
  if (props.room.type === 'dm' && others <= 1) text = t('Vu');
  else if (names.length <= 3) text = t('Vu par {noms}', { noms: names.join(', ') });
  else text = t('Vu par {noms} et {n} autres', { noms: names.slice(0, 2).join(', '), n: names.length - 2 });
  return { text, title: names.join(', ') };
});

/** Messages avec séparateurs de jour, ligne « Nouveaux messages » et regroupement. */
const rows = computed(() => {
  const items = data.value?.items ?? [];
  const dividerId = state.divider[props.room.id];
  let dividerPlaced = false;
  return items.map((m, i) => {
    const prev = items[i - 1];
    const newDay = !prev || new Date(prev.createdAt).toDateString() !== new Date(m.createdAt).toDateString();
    let divider = false;
    if (!dividerPlaced && dividerId != null && m.id > dividerId && m.user?.id !== state.me.id) {
      divider = true;
      dividerPlaced = true;
    }
    const compact = !newDay && !divider && prev && prev.user?.id === m.user?.id && prev.user?.displayName === m.user?.displayName && m.createdAt - prev.createdAt < GROUP_MS && !prev.thread;
    return { m, newDay, divider, compact };
  });
});

/** Position du défilement après chaque mise à jour de la liste. */
function position() {
  const box = el.value;
  if (!box || !data.value?.loaded) return;
  const items = data.value.items;
  const firstId = items[0]?.id ?? null;
  const lastId = items[items.length - 1]?.id ?? null;
  const highlightId = state.highlightId;

  if (highlightId && highlightId !== st.highlighted && items.some((m) => m.id === highlightId)) {
    box.querySelector(`[data-id="${highlightId}"]`)?.scrollIntoView({ block: 'center' });
    st.highlighted = highlightId;
    st.positioned = true;
    st.atBottom = false;
  } else if (!st.positioned) {
    const divider = box.querySelector('.new-divider');
    if (divider) divider.scrollIntoView({ block: 'center' });
    else box.scrollTop = box.scrollHeight;
    st.positioned = true;
  } else if (st.firstId !== null && firstId !== st.firstId && lastId === st.lastId) {
    // Messages plus anciens ajoutés en haut : on garde la position de lecture.
    box.scrollTop += box.scrollHeight - st.height;
  } else if (lastId !== st.lastId) {
    const last = items[items.length - 1];
    if (st.atBottom || last?.user?.id === state.me.id) box.scrollTop = box.scrollHeight;
  } else if (st.atBottom) {
    box.scrollTop = box.scrollHeight; // réactions, modifications...
  }
  st.firstId = firstId;
  st.lastId = lastId;
  st.height = box.scrollHeight;
}

function onScroll() {
  const box = el.value;
  const d = data.value;
  st.atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 60;
  st.height = box.scrollHeight;
  if (box.scrollTop < 300 && d?.hasMore && !d.loadingOlder) loadOlder(props.room.id);
  if (box.scrollHeight - box.scrollTop - box.clientHeight < 300 && d?.hasNewer && !d.loadingNewer) loadNewer(props.room.id);
}

// Une image qui finit de charger agrandit la liste : on reste collé en bas.
function onImageLoad(e) {
  if (e.target.tagName === 'IMG' && st.atBottom) el.value.scrollTop = el.value.scrollHeight;
}

onMounted(() => {
  el.value.addEventListener('load', onImageLoad, true);
  position();
});
onUpdated(position);
onBeforeUnmount(() => el.value?.removeEventListener('load', onImageLoad, true));
</script>

<template>
  <div ref="el" class="messages" @scroll="onScroll">
    <div v-if="!data?.loaded" class="loading">{{ t('Chargement…') }}</div>
    <template v-else>
      <div v-if="!data.hasMore" class="room-start">
        <h3>{{ room.type === 'dm' ? t('Début de votre conversation avec {nom}', { nom: room.name }) : t('Bienvenue dans #{nom}', { nom: room.name }) }}</h3>
        <p v-if="room.topic">{{ room.topic }}</p>
      </div>
      <div v-if="data.loadingOlder" class="loading">{{ t('Chargement…') }}</div>
      <template v-for="row in rows" :key="row.m.id">
        <div v-if="row.newDay" class="day-divider"><span>{{ formatDay(row.m.createdAt) }}</span></div>
        <div v-if="row.divider" class="new-divider"><span>{{ t('Nouveaux messages') }}</span></div>
        <Message :message="row.m" :compact="!!row.compact" :highlight="row.m.id === state.highlightId" :can-moderate="moderate" />
      </template>
      <div v-if="seen" class="seen-by" :title="seen.title">{{ seen.text }}</div>
      <button v-if="data.hasNewer" class="jump-latest" @click="loadLatest(room.id)">{{ t('Revenir aux messages récents') }}</button>
    </template>
  </div>
</template>
