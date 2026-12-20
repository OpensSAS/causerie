<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, sendMessage, sendTyping, uploadFiles, toast, setDraft, dropDraft, runCommand, commandIn, scheduleMessage, attempt } from '../store.js';
import { renderMarkdown } from '../markdown.js';
import { formatDateTime } from '../format.js';
import WhenPicker from './WhenPicker.vue';
import PollModal from '../modals/PollModal.vue';
import { formatSize } from '../format.js';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';
import { t } from '../i18n.js';
import EmojiPicker from './EmojiPicker.vue';
import GifPicker from './GifPicker.vue';
import RichEditor from './RichEditor.vue';
import VideoRecorder from './VideoRecorder.vue';
import { canRecord, openStream, stopStream, record, mediaError, clock } from '../recorder.js';

const props = defineProps({
  roomId: Number,
  parentId: { type: Number, default: null },
  placeholder: String,
  lastOwnMessageId: { type: Number, default: null },
});

// Brouillons : gardés par conversation et synchronisés entre appareils (voir store.js).
const drafts = {
  get: (k) => state.drafts[k],
  set: (k, v) => setDraft(props.roomId, props.parentId, v),
  delete: () => dropDraft(props.roomId, props.parentId),
};

const key = computed(() => `${props.roomId}:${props.parentId ?? ''}`);
const value = ref(drafts.get(key.value) ?? '');

// Brouillon modifié sur un autre appareil : repris ici, sauf si l'on est en train d'écrire.
const onRemoteDraft = (e) => {
  if (e.detail === key.value && !input.value?.isFocused()) value.value = state.drafts[key.value] ?? '';
};
onMounted(() => window.addEventListener('causerie:draft-remote', onRemoteDraft));
onBeforeUnmount(() => window.removeEventListener('causerie:draft-remote', onRemoteDraft));
const files = ref([]); // { id, file, status, attachment }
const members = ref([]);
const suggest = ref(null); // { query, start, index }
const sending = ref(false);
const dragging = ref(false);
const input = ref(null);
const fileInput = ref(null);

watch(key, (k) => {
  value.value = drafts.get(k) ?? '';
  files.value = [];
  suggest.value = null;
  if (!props.parentId) input.value?.focus();
});

// Membres pour l'autocomplétion des mentions (rechargés quand le nombre change).
const memberCount = computed(() => state.rooms[props.roomId]?.memberCount);
watch([() => props.roomId, memberCount], () => {
  api.get(`/rooms/${props.roomId}/members`).then((r) => (members.value = r.members)).catch(() => (members.value = []));
}, { immediate: true });


onMounted(() => {
  if (!props.parentId) input.value?.focus();
});

// Partage venu d'une autre application : déposé ici, à relire avant d'envoyer.
watch(() => state.shareFor, (s) => {
  if (!s || s.roomId !== props.roomId || props.parentId) return;
  state.shareFor = null;
  if (s.text) onEdited(value.value.trim() ? `${value.value}\n${s.text}` : s.text);
  addFiles(s.files);
}, { immediate: true });

// Texte modifié dans l'éditeur (le Markdown arrive par v-model).
function onEdited(v) {
  value.value = v;
  drafts.set(key.value, v);
  if (v.trim()) sendTyping(props.roomId, props.parentId);
}

// Autocomplétion des @mentions à partir du texte qui précède le curseur.
function onCaret(c) {
  // « /co… » au tout début du message : commandes.
  const cmd = c?.before.match(/^\/([a-z0-9_-]*)$/i);
  if (cmd && state.commands.length && value.value.trim().startsWith('/')) {
    suggest.value = { kind: 'command', query: cmd[1].toLowerCase(), length: cmd[0].length, index: suggest.value?.index ?? 0 };
    return;
  }
  const m = c?.before.match(/(^|\s)@([\p{L}\p{N}._-]*)$/u);
  suggest.value = m ? { kind: 'mention', query: m[2].toLowerCase(), length: m[2].length + 1, index: suggest.value?.index ?? 0 } : null;
}

const candidates = computed(() => {
  const s = suggest.value;
  if (!s) return [];
  if (s.kind === 'command') {
    return state.commands.filter((c) => c.name.startsWith(s.query)).slice(0, 8)
      .map((c) => ({ id: `cmd-${c.name}`, command: c }));
  }
  return [
    ...members.value.filter((u) => u.username.toLowerCase().startsWith(s.query) || u.displayName.toLowerCase().includes(s.query)),
    // Équipes : la mention prévient leurs membres présents dans le canal.
    ...state.teams.filter((t) => t.handle && (t.handle.startsWith(s.query) || t.name.toLowerCase().includes(s.query)))
      .map((t) => ({ id: `team-${t.id}`, username: t.handle, displayName: t.name, team: true })),
    ...['all', 'here'].filter((w) => w.startsWith(s.query))
      .map((w) => ({ id: `special-${w}`, username: w, displayName: w === 'all' ? t('Tous les membres') : t('Membres présents') })),
  ].slice(0, 8);
});

function pick(item) {
  const s = suggest.value;
  suggest.value = null;
  if (item.command) input.value?.replaceBefore(s.length, `/${item.command.name} `);
  else input.value?.replaceBefore(s.length, `@${item.username} `);
}

/* Commandes : réponses visibles de moi seul */
const ephemeral = computed(() => state.ephemeral[key.value] ?? []);
const dismiss = (id) => (state.ephemeral[key.value] = ephemeral.value.filter((e) => e.id !== id));

/* Programmer l'envoi */
const scheduling = ref(false);
async function schedule(at) {
  scheduling.value = false;
  const body = value.value.trim();
  if (files.value.some((f) => f.status === 'uploading')) return toast(t('Envoi des fichiers en cours…'), 'info');
  const attachmentIds = files.value.filter((f) => f.attachment).map((f) => f.attachment.id);
  if (!body && !attachmentIds.length) return toast(t('Écrivez d’abord le message à programmer'), 'info');
  const ok = await attempt(async () => {
    await scheduleMessage(props.roomId, props.parentId, body, at, attachmentIds);
    return true;
  });
  if (ok) {
    files.value = [];
    value.value = '';
    input.value?.clear();
    drafts.delete(key.value);
    toast(t('Message programmé pour le {date}', { date: formatDateTime(at) }), 'info');
  }
}

const polling = ref(false);

const emojiOpen = ref(false);
function insertEmoji(emoji) {
  emojiOpen.value = false;
  input.value?.insertText(emoji);
}

async function addFiles(list) {
  const arr = [...list];
  if (!arr.length) return;
  const entries = arr.map((file) => ({ id: Math.random(), file, status: 'uploading', attachment: null }));
  files.value.push(...entries);
  for (const entry of entries) {
    try {
      const [attachment] = await uploadFiles([entry.file]);
      const f = files.value.find((x) => x.id === entry.id);
      if (f) Object.assign(f, { status: 'done', attachment });
    } catch (err) {
      toast(err.message);
      files.value = files.value.filter((x) => x.id !== entry.id);
    }
  }
}

// GIF : un clic l'envoie tel quel (son adresse chez le fournisseur), sans toucher au brouillon.
const gifOpen = ref(false);
async function sendGif(gif) {
  gifOpen.value = false;
  await attempt(() => sendMessage(props.roomId, { body: gif.url, parentId: props.parentId, keepDraft: true }));
  input.value?.focus();
}

let savedQuote = null;
const quoting = computed(() => state.quoting[key.value]);
const onFocusRequest = (e) => {
  if (e.detail === key.value) input.value?.focus();
};
onMounted(() => window.addEventListener('causerie:focus-composer', onFocusRequest));
onBeforeUnmount(() => window.removeEventListener('causerie:focus-composer', onFocusRequest));

async function submit() {
  if (sending.value) return;
  if (files.value.some((f) => f.status === 'uploading')) return toast(t('Envoi des fichiers en cours…'), 'info');
  const body = value.value.trim();
  const attachmentIds = files.value.map((f) => f.attachment.id);
  if (!body && attachmentIds.length === 0) return;
  if (commandIn(body) && !attachmentIds.length) return submitCommand(body);
  sending.value = true;
  // La zone est vidée tout de suite ; en cas d'échec, le texte et les fichiers reviennent.
  const savedValue = value.value;
  const savedFiles = files.value;
  value.value = '';
  input.value?.clear();
  drafts.delete(key.value);
  files.value = [];
  try {
    const quote = state.quoting[key.value];
    delete state.quoting[key.value];
    savedQuote = quote;
    await sendMessage(props.roomId, { body, parentId: props.parentId, attachmentIds, quotedId: quote?.id ?? null });
  } catch (err) {
    toast(err.message);
    value.value = savedValue;
    drafts.set(key.value, savedValue);
    files.value = savedFiles;
    if (savedQuote) state.quoting[key.value] = savedQuote;
  } finally {
    sending.value = false;
    // Ne pas voler le focus si l'on est passé ailleurs entre-temps (modification d'un message…).
    const active = document.activeElement;
    if (!active || active === document.body || input.value?.isFocused()) input.value?.focus();
  }
}

async function submitCommand(body) {
  sending.value = true;
  const saved = value.value;
  value.value = '';
  input.value?.clear();
  drafts.delete(key.value);
  try {
    await runCommand(props.roomId, props.parentId, body);
  } catch (err) {
    toast(err.message);
    value.value = saved;
    drafts.set(key.value, saved);
  } finally {
    sending.value = false;
    input.value?.focus();
  }
}

/** Touches interceptées avant l'éditeur : navigation dans les suggestions de mentions. */
function keyHandler(e) {
  const s = suggest.value;
  const list = candidates.value;
  if (!s || !list.length) return false;
  if (e.key === 'ArrowDown') { s.index = (s.index + 1) % list.length; return true; }
  if (e.key === 'ArrowUp') { s.index = (s.index - 1 + list.length) % list.length; return true; }
  if (e.key === 'Enter' || e.key === 'Tab') { pick(list[s.index % list.length]); return true; }
  if (e.key === 'Escape') { suggest.value = null; return true; }
  return false;
}

function editLast() {
  if (props.lastOwnMessageId) window.dispatchEvent(new CustomEvent('causerie:edit', { detail: props.lastOwnMessageId }));
}

function onDragOver(e) {
  if (e.dataTransfer.types.includes('Files')) {
    e.preventDefault();
    dragging.value = true;
  }
}

function onDrop(e) {
  e.preventDefault();
  dragging.value = false;
  addFiles(e.dataTransfer.files);
}

function onBlur() {
  setTimeout(() => (suggest.value = null), 150);
}

/* Messages vocaux et vidéo : envoyés tout de suite, seuls, sans toucher au texte en cours. */
const recordingOk = canRecord();
const voice = ref(null); // { stream, recorder, elapsed, timer }
const videoOpen = ref(false);

async function startVoice() {
  if (voice.value) return;
  try {
    const stream = await openStream('audio');
    const recorder = record(stream, 'audio');
    voice.value = { stream, recorder, elapsed: 0 };
    voice.value.timer = setInterval(() => voice.value && (voice.value.elapsed = (Date.now() - recorder.started) / 1000), 250);
  } catch (e) {
    toast(mediaError(e, 'audio'));
  }
}

function endVoice() {
  const v = voice.value;
  voice.value = null;
  if (!v) return null;
  clearInterval(v.timer);
  return v;
}

function cancelVoice() {
  const v = endVoice();
  v?.recorder.cancel();
  stopStream(v?.stream);
}

async function finishVoice() {
  const v = endVoice();
  if (!v) return;
  const file = await v.recorder.stop();
  stopStream(v.stream);
  if (v.elapsed < 0.8) return toast(t('Message vocal trop court'), 'info');
  sendMedia(file);
}

async function sendMedia(file) {
  await attempt(async () => {
    const [attachment] = await uploadFiles([file]);
    await sendMessage(props.roomId, { body: '', parentId: props.parentId, attachmentIds: [attachment.id], keepDraft: true });
  });
}
onBeforeUnmount(cancelVoice);

/* Menu « + » : actions moins fréquentes. */
const moreOpen = ref(false);
const closeMore = () => (moreOpen.value = false);
onMounted(() => document.addEventListener('click', closeMore));
onBeforeUnmount(() => document.removeEventListener('click', closeMore));
function moreAction(fn) {
  moreOpen.value = false;
  fn();
}

function onFileChosen(e) {
  addFiles(e.target.files);
  e.target.value = '';
}
</script>

<template>
  <div class="composer" :class="{ dragging }" @dragover="onDragOver" @dragleave="dragging = false" @drop="onDrop">
    <ul v-if="suggest && candidates.length" class="mention-suggest">
      <li v-for="(u, i) in candidates" :key="u.id">
        <button v-if="u.command" :class="{ active: i === suggest.index }" @mousedown.prevent="pick(u)">
          <Icon name="code" />
          <strong>/{{ u.command.name }}</strong> <span>{{ u.command.usageHint }} {{ u.command.description ? '— ' + u.command.description : '' }}</span>
        </button>
        <button v-else :class="{ active: i === suggest.index }" @mousedown.prevent="pick(u)">
          <Avatar v-if="typeof u.id === 'number'" :user="state.users[u.id] ?? u" :size="22" />
          <Icon v-else :name="u.team ? 'team' : 'at'" />
          <strong>{{ u.displayName }}</strong> <span>@{{ u.username }}</span>
        </button>
      </li>
    </ul>
    <div v-for="e in ephemeral" :key="e.id" class="ephemeral">
      <div class="ephemeral-head">
        <strong>{{ e.name }}</strong> <span>{{ t('{commande} · visible uniquement par vous', { commande: e.command }) }}</span>
        <button class="icon-btn small" :title="t('Masquer')" @click="dismiss(e.id)"><Icon name="x" :size="14" /></button>
      </div>
      <div class="ephemeral-body" v-html="renderMarkdown(e.text, state.me.username)" />
    </div>
    <WhenPicker v-if="scheduling" up :title="t('Envoyer plus tard')" @pick="schedule" @close="scheduling = false" />
    <PollModal v-if="polling" :room-id="roomId" :parent-id="parentId" @close="polling = false" />
    <EmojiPicker v-if="emojiOpen" class="composer-emoji" @pick="insertEmoji" @close="emojiOpen = false; input?.focus()" />
    <GifPicker v-if="gifOpen" class="composer-emoji" @pick="sendGif" @close="gifOpen = false; input?.focus()" />
    <div v-if="quoting" class="quote-bar">
      <Icon name="quote" :size="16" />
      <span><strong>{{ quoting.user?.displayName ?? '?' }}</strong> {{ quoting.body.slice(0, 140) || t('Fichier joint') }}</span>
      <button class="icon-btn small" :title="t('Ne plus citer')" @click="delete state.quoting[key]"><Icon name="x" :size="14" /></button>
    </div>
    <div v-if="files.length" class="pending-files">
      <span v-for="f in files" :key="f.id" class="pending-file" :class="f.status">
        <Icon name="file" :size="14" /> {{ f.file.name }} <small>{{ formatSize(f.file.size) }}</small>
        <button :title="t('Retirer')" @click="files = files.filter((x) => x.id !== f.id)"><Icon name="x" :size="12" /></button>
      </span>
    </div>
    <VideoRecorder v-if="videoOpen" @done="sendMedia" @close="videoOpen = false" />
    <div v-if="moreOpen" class="popover composer-more" @click.stop>
      <button @click="moreAction(() => (polling = true))"><Icon name="poll" /> {{ t('Sondage') }}</button>
      <button :disabled="!value.trim() && !files.length" @click="moreAction(() => (scheduling = true))"><Icon name="clock" /> {{ t('Envoyer plus tard') }}</button>
      <div class="menu-label">{{ t('Raccourcis') }}</div>
      <p class="composer-keys">{{ t('Entrée : envoyer · Maj+Entrée : nouvelle ligne') }}<br />{{ t('↑ : modifier mon dernier message') }}<template v-if="state.commands.length"><br />{{ t('/ : commandes') }}</template></p>
    </div>
    <input ref="fileInput" type="file" multiple hidden @change="onFileChosen" />
    <RichEditor ref="input" class="composer-input" toolbar-below :toolbar="!voice" :model-value="value" :placeholder="placeholder"
      :key-handler="keyHandler" @update:model-value="onEdited" @caret="onCaret" @submit="submit" @arrow-up-empty="editLast"
      @paste-files="addFiles" @blur="onBlur">
      <template #start>
        <button type="button" class="tool" :title="t('Emoji')" @click="gifOpen = false; emojiOpen = !emojiOpen"><Icon name="smile" :size="18" /></button>
        <button v-if="state.gifs.provider" type="button" class="tool gif-tool" :title="t('Envoyer un GIF')" @click="emojiOpen = false; gifOpen = !gifOpen">GIF</button>
        <span class="sep" />
      </template>
      <template #end>
        <span class="sep" />
        <template v-if="recordingOk">
          <button type="button" class="tool" :title="t('Message vocal')" @click="startVoice"><Icon name="mic" :size="18" /></button>
          <button type="button" class="tool" :title="t('Message vidéo')" @click="videoOpen = !videoOpen"><Icon name="video" :size="18" /></button>
        </template>
        <button type="button" class="tool" :title="t('Joindre un fichier')" @click="fileInput.click()"><Icon name="clip" :size="18" /></button>
        <button type="button" class="tool" :class="{ active: moreOpen }" :title="t('Plus : sondage, envoi programmé…')" @click.stop="moreOpen = !moreOpen">
          <Icon name="plus" :size="18" />
        </button>
        <button type="button" class="tool send" :title="t('Envoyer (Entrée)')" :disabled="sending || (!value.trim() && !files.length)" @click="submit">
          <Icon name="send" :size="18" />
        </button>
      </template>
    </RichEditor>
    <div v-if="voice" class="voice-bar" role="status">
      <button type="button" class="tool" :title="t('Annuler le message vocal')" @click="cancelVoice"><Icon name="x" :size="18" /></button>
      <span class="rec-dot">{{ t('Enregistrement… {duree}', { duree: clock(voice.elapsed) }) }}</span>
      <button type="button" class="tool send" :title="t('Envoyer le message vocal')" @click="finishVoice"><Icon name="send" :size="18" /></button>
    </div>
  </div>
</template>
