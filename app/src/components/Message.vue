<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue';
import { renderMarkdown, isEmojiOnly } from '../markdown.js';
import {
  state, toggleReaction, deleteMessage, editMessage, openThread, markUnreadFrom, attempt, toast,
  quoteMessage, messageLink, setPinned, setSaved, jumpToMessage, firstLink, setReminder,
  startDiscussion, openRoom, joinRoom, openProfile, joinCall, can,
} from '../store.js';
import PollView from './PollView.vue';
import WhenPicker from './WhenPicker.vue';
import { absolute } from '../api.js';
import { formatTime, formatDateTime, formatSize, QUICK_EMOJIS, authorStyle } from '../format.js';
import Avatar from './Avatar.vue';
import Icon from './Icon.vue';
import EmojiPicker from './EmojiPicker.vue';
import Emoji from './Emoji.vue';
import LinkPreview from './LinkPreview.vue';
import { gifOf } from '../gifs.js';
import HistoryModal from '../modals/HistoryModal.vue';
import RichEditor from './RichEditor.vue';
import { t } from '../i18n.js';

const props = defineProps({
  message: Object,
  compact: Boolean,
  inThread: Boolean,
  highlight: Boolean,
  canModerate: Boolean,
});

const editing = ref(false);
const canDiscuss = computed(() => state.me.role !== 'guest' && can('create-discussion') && !state.rooms[props.message.roomId]?.parentId);
/** Ouvre la discussion annoncée (la rejoint si elle est publique). */
async function openDiscussion() {
  const id = props.message.discussion.id;
  if (state.rooms[id]) return openRoom(id);
  await attempt(() => joinRoom(id));
}
const reminding = ref(false);
const reminder = computed(() => state.scheduled.reminders.find((r) => r.messageId === props.message.id));
async function remind(at) {
  reminding.value = false;
  if (await attempt(async () => { await setReminder(props.message.id, at); return true; })) {
    toast(t('Rappel prévu le {date}', { date: formatDateTime(at) }), 'info');
  }
}
const more = ref(false);
const picker = ref(false);
const fullPicker = ref(false);
const draft = ref('');
const editor = ref(null);

const mine = computed(() => props.message.user?.id === state.me.id);
const author = computed(() => (props.message.user ? state.users[props.message.user.id] ?? props.message.user : null));
const html = computed(() => renderMarkdown(props.message.body, state.me.username));
const bigEmoji = computed(() => isEmojiOnly(props.message.body));
const isImage = (a) => a.mime.startsWith('image/') && a.mime !== 'image/svg+xml';
const isAudio = (a) => ['audio/webm', 'audio/ogg', 'audio/mp4', 'audio/mpeg'].includes(a.mime);
const isVideo = (a) => ['video/webm', 'video/mp4'].includes(a.mime);
// Les enregistrements faits dans le navigateur n'annoncent pas leur durée : on la fait calculer.
function fixDuration(e) {
  const el = e.target;
  if (el.duration !== Infinity) return;
  el.currentTime = 1e7;
  el.addEventListener('timeupdate', () => (el.currentTime = 0), { once: true });
}
const room = computed(() => state.rooms[props.message.roomId]);
const showHistory = ref(false);
// L'historique des modifications : modérateurs du salon et auteur.
const canSeeHistory = computed(() => props.canModerate || mine.value);
const canPin = computed(() => !props.message.parentId && (props.canModerate || room.value?.type === 'dm'));
const saved = computed(() => !!state.saved[props.message.id]);
// Message fait d'un seul GIF (Giphy, Klipy) : affiché comme une image, sans aperçu de lien.
// Image introuvable chez le fournisseur : on retombe sur le lien.
const gifBroken = ref(false);
const gif = computed(() => (gifBroken.value ? null : gifOf(props.message.body)));
const link = computed(() => (gif.value ? null : firstLink(props.message.body)));
const quoteHtml = computed(() => (props.message.quote ? renderMarkdown(props.message.quote.body, state.me.username) : ''));

// Le menu s'ouvre vers le haut s'il n'y a pas la place en dessous.
const menuUp = ref(false);
function toggleMore(e) {
  picker.value = false;
  if (!more.value) {
    menuUp.value = !roomBelow(e.currentTarget, 240);
  }
  more.value = !more.value;
}

function menu(fn) {
  more.value = false;
  attempt(fn);
}

async function copyLink() {
  await navigator.clipboard.writeText(messageLink(props.message));
  toast(t('Lien copié'), 'info');
}

function openQuote() {
  const q = props.message.quote;
  attempt(() => jumpToMessage({ id: q.id, parentId: q.parentId, roomId: props.message.roomId }));
}

const names = (ids) => ids.map((id) => state.users[id]?.displayName ?? '?').join(', ');

async function startEdit() {
  draft.value = props.message.body;
  editing.value = true;
  await nextTick();
  editor.value?.focus();
}

async function save() {
  if (draft.value.trim() === props.message.body) {
    editing.value = false;
    return;
  }
  const ok = await attempt(async () => {
    await editMessage(props.message.id, draft.value);
    return true;
  });
  if (ok) editing.value = false;
}


async function remove() {
  const replies = props.message.thread?.count;
  const question = replies
    ? t('Supprimer définitivement ce message et sa réponse ? | Supprimer définitivement ce message et ses {n} réponses ?', replies)
    : t('Supprimer définitivement ce message ?');
  if (!confirm(question)) return;
  await attempt(() => deleteMessage(props.message.id));
}

// Vers le haut ou vers le bas selon la place disponible dans la liste.
function roomBelow(el, needed) {
  const list = el.closest('.messages, .thread-scroll') ?? document.body;
  return list.getBoundingClientRect().bottom - el.getBoundingClientRect().bottom >= needed;
}
const pickerUp = ref(false);
function togglePicker(e) {
  more.value = false;
  fullPicker.value = false;
  if (!picker.value) pickerUp.value = !roomBelow(e.currentTarget, 380);
  picker.value = !picker.value;
}

function react(emoji) {
  picker.value = false;
  fullPicker.value = false;
  attempt(() => toggleReaction(props.message.id, emoji));
}

// Flèche haut dans la zone de saisie : modifier son dernier message.
const onEditLast = (e) => {
  if (e.detail === props.message.id) startEdit();
};
onMounted(() => window.addEventListener('causerie:edit', onEditLast));
onBeforeUnmount(() => window.removeEventListener('causerie:edit', onEditLast));
</script>

<template>
  <div class="message" :class="{ compact, highlight, editing, pinned: message.pinnedAt && !inThread }" :data-id="message.id"
    @mouseleave="picker = false; fullPicker = false; more = false">
    <div class="message-gutter">
      <time v-if="compact" class="hover-time" :title="formatDateTime(message.createdAt)">{{ formatTime(message.createdAt) }}</time>
      <button v-else class="avatar-btn" :disabled="!author" :aria-label="author ? t('Profil de {nom}', { nom: author.displayName }) : null"
        @click="author && openProfile(author.id, $event)">
        <Avatar :user="author ?? { id: 0, displayName: '?' }" :size="36" />
      </button>
    </div>
    <div class="message-main">
      <div v-if="!compact" class="message-head">
        <button v-if="author" class="author-name" :style="authorStyle(author.id)" @click="openProfile(author.id, $event)">{{ author.displayName }}</button>
        <strong v-else>{{ t('Compte supprimé') }}</strong>
        <span v-if="author?.statusEmoji && author?.statusText" class="author-status" :title="author.statusText"><Emoji :value="author.statusEmoji" /></span>
        <span v-if="author?.role === 'guest'" class="guest-badge" :title="t('Compte invité : ne voit que les canaux où il a été ajouté')">{{ t('invité') }}</span>
        <span v-if="author?.bot" class="bot-badge" :title="t('Publié automatiquement (bot, webhook ou commande)')">BOT</span>
        <span v-else-if="author" class="username">@{{ author.username }}</span>
        <time :title="formatDateTime(message.createdAt)">{{ formatTime(message.createdAt) }}</time>
        <span v-if="message.pinnedAt" class="mark" :title="t('Message épinglé')"><Icon name="pin" :size="13" /> {{ t('Épinglé') }}</span>
        <span v-if="saved" class="mark" :title="t('Mis de côté')"><Icon name="bookmark" :size="13" /></span>
        <span v-if="reminder" class="mark" :title="t('Rappel le {date}', { date: formatDateTime(reminder.remindAt) })"><Icon name="clock" :size="13" /></span>
      </div>

      <button v-if="message.quote" class="quote-card" :title="t('Aller au message cité')" @click="openQuote">
        <span class="quote-head"><Icon name="quote" :size="13" /> {{ message.quote.user?.displayName ?? t('Compte supprimé') }}
          · {{ formatDateTime(message.quote.createdAt) }}</span>
        <span class="quote-body" v-html="quoteHtml" />
      </button>

      <div v-if="editing" class="edit-box">
        <RichEditor ref="editor" v-model="draft" autofocus class="edit-input" :placeholder="t('Message')" @submit="save" @escape="editing = false" />
        <small>{{ t('Échap pour annuler · Entrée pour enregistrer') }}</small>
      </div>
      <div v-else-if="message.body" class="message-body" :class="{ 'big-emoji': bigEmoji }">
        <a v-if="gif" class="gif-embed" :href="gif" target="_blank" rel="noopener noreferrer"><img :src="gif" :alt="t('GIF animé')" loading="lazy" @error="gifBroken = true" /></a>
        <span v-else v-html="html" />
        <button v-if="message.editedAt && canSeeHistory" class="edited link" :title="t(`Modifié le {date} : voir l'historique`, { date: formatDateTime(message.editedAt) })" @click="showHistory = true"> {{ t('(modifié)') }}</button>
        <span v-else-if="message.editedAt" class="edited" :title="formatDateTime(message.editedAt)"> {{ t('(modifié)') }}</span>
        <HistoryModal v-if="showHistory" :message-id="message.id" @close="showHistory = false" />
      </div>

      <PollView v-if="message.poll" :message="message" :can-moderate="canModerate" />

      <LinkPreview v-if="link && !editing && !message.poll" :url="link" />

      <div v-if="message.attachments.length" class="attachments">
        <template v-for="a in message.attachments" :key="a.id">
          <a v-if="isImage(a)" :href="absolute(a.url)" target="_blank" rel="noreferrer" class="attachment-image">
            <img :src="absolute(a.url)" :alt="a.filename" loading="lazy" />
          </a>
          <audio v-else-if="isAudio(a)" class="attachment-media" :src="absolute(a.url)" controls preload="metadata" :title="a.filename" @loadedmetadata="fixDuration" />
          <video v-else-if="isVideo(a)" class="attachment-media" :src="absolute(a.url)" controls preload="metadata" playsinline :title="a.filename" @loadedmetadata="fixDuration" />
          <a v-else :href="absolute(a.url)" target="_blank" rel="noreferrer" class="attachment-file">
            <Icon name="file" :size="22" />
            <span><strong>{{ a.filename }}</strong><small>{{ formatSize(a.size) }}</small></span>
          </a>
        </template>
      </div>

      <div v-if="message.reactions.length" class="reactions">
        <button v-for="r in message.reactions" :key="r.emoji" class="reaction" :class="{ mine: r.userIds.includes(state.me.id) }"
          :title="names(r.userIds)" @click="attempt(() => toggleReaction(message.id, r.emoji))">
          <Emoji :value="r.emoji" /> {{ r.userIds.length }}
        </button>
      </div>

      <div v-if="message.call" class="call-card">
        <Icon :name="message.call.audio ? 'phone' : 'video'" :size="20" />
        <span><strong>{{ message.call.audio ? t('Appel audio') : t('Appel vidéo') }}</strong>
          <small>{{ t('Lancé à {heure}', { heure: formatTime(message.createdAt) }) }}</small></span>
        <button class="btn primary small" @click="attempt(() => joinCall(message.id))">{{ t('Rejoindre') }}</button>
      </div>

      <button v-if="message.discussion" class="discussion-card" @click="openDiscussion">
        <Icon name="discussion" :size="18" />
        <span><strong>{{ message.discussion.name }}</strong>
          <small>{{ t('{n} message | {n} messages', message.discussion.messageCount) }}<template v-if="message.discussion.lastAt"> · {{ t('dernier {date}', { date: formatDateTime(message.discussion.lastAt) }) }}</template></small></span>
      </button>

      <button v-if="!inThread && message.thread" class="thread-summary" @click="attempt(() => openThread(message.id))">
        <span class="thread-avatars">
          <Avatar v-for="id in message.thread.userIds.slice(0, 3)" :key="id" :user="state.users[id] ?? { id }" :size="20" />
        </span>
        <strong>{{ t('{n} réponse | {n} réponses', message.thread.count) }}</strong>
        <span>{{ t('Dernière à {heure}', { heure: formatTime(message.thread.lastAt) }) }}</span>
      </button>
    </div>

    <div v-if="!editing" class="message-actions">
      <button v-if="can('react')" :title="t('Réagir')" @click="togglePicker"><Icon name="smile" /></button>
      <button v-if="!inThread" :title="t('Répondre dans un fil')" @click="attempt(() => openThread(message.id))"><Icon name="thread" /></button>
      <button :title="t('Citer')" @click="quoteMessage(message, inThread)"><Icon name="quote" /></button>
      <button v-if="mine && can('edit-own-messages')" :title="t('Modifier')" @click="startEdit"><Icon name="edit" /></button>
      <button :title="t(`Plus d'actions`)" @click="toggleMore"><Icon name="more" /></button>
      <div v-if="more" class="popover message-menu" :class="{ up: menuUp }">
        <button v-if="!inThread" @click="menu(() => markUnreadFrom(message))"><Icon name="unread" /> {{ t(`Marquer non lu à partir d'ici`) }}</button>
        <button v-if="!inThread && canDiscuss" @click="menu(() => startDiscussion(message))"><Icon name="discussion" /> {{ t('Lancer une discussion') }}</button>
        <button @click="menu(copyLink)"><Icon name="link" /> {{ t('Copier le lien') }}</button>
        <button @click="more = false; reminding = true"><Icon name="clock" /> {{ reminder ? t('Changer le rappel') : t('Me le rappeler…') }}</button>
        <button @click="menu(() => setSaved(message, !saved))"><Icon name="bookmark" /> {{ saved ? t('Ne plus garder de côté') : t('Mettre de côté') }}</button>
        <button v-if="canPin" @click="menu(() => setPinned(message, !message.pinnedAt))"><Icon name="pin" /> {{ message.pinnedAt ? t('Désépingler') : t('Épingler') }}</button>
        <button v-if="mine || canModerate" class="danger" @click="more = false; remove()"><Icon name="trash" /> {{ t('Supprimer') }}</button>
      </div>
      <WhenPicker v-if="reminding" class="message-menu" :up="menuUp" :title="t('Me rappeler ce message')" @pick="remind" @close="reminding = false" />
      <div v-if="picker && !fullPicker" class="emoji-picker" :class="{ up: pickerUp }">
        <button v-for="e in QUICK_EMOJIS" :key="e" @click="react(e)">{{ e }}</button>
        <button class="emoji-more" :title="t('Tous les emojis')" @click="fullPicker = true"><Icon name="plus" :size="18" /></button>
      </div>
      <EmojiPicker v-if="picker && fullPicker" class="reaction-panel" :class="{ up: pickerUp }" @pick="react" @close="picker = false" />
    </div>
  </div>
</template>
