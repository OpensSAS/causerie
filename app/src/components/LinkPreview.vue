<script setup>
// Carte d'aperçu sous un message : titre, description, image de la page liée.
// Vidéo YouTube : lisible sur place, mais chargée seulement au clic (YouTube ne voit rien avant).
// Ticket ou demande de fusion GitHub / GitLab : son état (ouvert, fermé, fusionné…).
import { computed, ref, watch } from 'vue';
import { absolute } from '../api.js';
import { fetchPreview } from '../store.js';
import Icon from './Icon.vue';
import { t } from '../i18n.js';

const props = defineProps({ url: String });
const preview = ref(null);
const imageOk = ref(true);
const playing = ref(false);

watch(
  () => props.url,
  async (url) => {
    preview.value = null;
    imageOk.value = true;
    playing.value = false;
    const p = await fetchPreview(url);
    if (url === props.url) preview.value = p;
  },
  { immediate: true },
);

/** Identifiant de la vidéo YouTube (watch, youtu.be, shorts, embed, live), ou null. */
const youtube = computed(() => {
  let u;
  try {
    u = new URL(props.url);
  } catch {
    return null;
  }
  const host = u.hostname.replace(/^(www|m|music)\./, '');
  let id = null;
  if (host === 'youtu.be') id = u.pathname.slice(1).split('/')[0];
  else if (host === 'youtube.com' || host === 'youtube-nocookie.com') {
    id = u.pathname === '/watch' ? u.searchParams.get('v') : u.pathname.match(/^\/(?:shorts|embed|live)\/([^/?#]+)/)?.[1];
  }
  if (!id || !/^[\w-]{6,20}$/.test(id)) return null;
  // Début à une minute précise : ?t=90 ou ?t=1m30s.
  const t = u.searchParams.get('t') ?? u.searchParams.get('start');
  let start = 0;
  if (t) {
    const m = t.match(/^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s?)?$/);
    if (m) start = Number(m[1] ?? 0) * 3600 + Number(m[2] ?? 0) * 60 + Number(m[3] ?? 0);
  }
  return { id, start };
});
const embed = computed(() => (youtube.value
  ? `https://www.youtube-nocookie.com/embed/${youtube.value.id}?autoplay=1&rel=0${youtube.value.start ? `&start=${youtube.value.start}` : ''}`
  : ''));

const ticket = computed(() => preview.value?.ticket ?? null);
const STATES = {
  open: [t('Ouvert'), 'open'], draft: [t('Brouillon'), 'draft'], merged: [t('Fusionné'), 'merged'],
  closed: [t('Fermé'), 'closed'], not_planned: [t('Fermé, non prévu'), 'closed'],
};
const ticketState = computed(() => {
  const s = ticket.value?.state;
  // Ticket fermé « terminé » : violet comme sur GitHub ; demande de fusion fermée sans fusion : rouge.
  if (s === 'closed' && ticket.value.kind === 'issue') return [t('Terminé'), 'merged'];
  return STATES[s] ?? [s, 'closed'];
});
</script>

<template>
  <div v-if="youtube && preview" class="link-preview video-preview">
    <iframe v-if="playing" :src="embed" :title="preview.title || t('Vidéo YouTube')" allow="autoplay; encrypted-media; picture-in-picture; fullscreen"
      allowfullscreen referrerpolicy="strict-origin-when-cross-origin" />
    <button v-else class="video-poster" :title="t('Lire : {titre}', { titre: preview.title })" @click="playing = true">
      <img v-if="preview.image && imageOk" :src="absolute(preview.image)" alt="" loading="lazy" @error="imageOk = false" />
      <span class="video-play"><Icon name="play" :size="26" /></span>
    </button>
    <a class="video-caption" :href="preview.url" target="_blank" rel="noopener noreferrer">
      <small>YouTube</small> <strong>{{ preview.title }}</strong>
    </a>
  </div>

  <a v-else-if="ticket" class="link-preview ticket-preview" :href="preview.url" target="_blank" rel="noopener noreferrer">
    <span class="lp-text">
      <small>{{ ticket.forge }} · {{ ticket.project }}</small>
      <strong>
        <span class="ticket-state" :class="ticketState[1]">
          <Icon :name="ticket.kind === 'pull' ? 'merge' : 'issue'" :size="13" /> {{ ticketState[0] }}
        </span>
        {{ preview.title }} <span class="muted">{{ ticket.kind === 'pull' && ticket.forge === 'GitLab' ? '!' : '#' }}{{ ticket.number }}</span>
      </strong>
      <span class="lp-desc">
        <template v-if="ticket.author">{{ ticket.kind === 'pull' ? t('Demande de fusion de {auteur}', { auteur: ticket.author }) : t('Ticket de {auteur}', { auteur: ticket.author }) }}</template><template v-else>{{ ticket.kind === 'pull' ? t('Demande de fusion') : t('Ticket') }}</template>
        <template v-if="ticket.comments"> · {{ t('{n} commentaire | {n} commentaires', ticket.comments) }}</template>
      </span>
      <span v-if="ticket.labels?.length" class="ticket-labels">
        <span v-for="l in ticket.labels" :key="l" class="ticket-label">{{ l }}</span>
      </span>
    </span>
  </a>

  <a v-else-if="preview" class="link-preview" :href="preview.url" target="_blank" rel="noopener noreferrer">
    <span class="lp-text">
      <small v-if="preview.site">{{ preview.site }}</small>
      <strong v-if="preview.title">{{ preview.title }}</strong>
      <span v-if="preview.description" class="lp-desc">{{ preview.description }}</span>
    </span>
    <img v-if="preview.image && imageOk" :src="absolute(preview.image)" alt="" loading="lazy" @error="imageOk = false" />
  </a>
</template>
