<script setup>
/**
 * Zone de saisie visuelle : on voit le gras, les listes, les liens en écrivant.
 * Le texte échangé avec le reste de l'application reste du Markdown (v-model).
 * Les raccourcis Markdown tapés à la main (**gras**, - liste, # titre, ```) sont convertis à la volée.
 */
import { onBeforeUnmount, ref, watch } from 'vue';
import { useEditor, EditorContent } from '@tiptap/vue-3';
import { Extension } from '@tiptap/core';
import StarterKit from '@tiptap/starter-kit';
import { Placeholder } from '@tiptap/extensions';
import { docToMarkdown, markdownToEditorHtml } from '../rich.js';
import Icon from './Icon.vue';
import { t } from '../i18n.js';

const props = defineProps({
  modelValue: { type: String, default: '' },
  placeholder: String,
  // Appelée à chaque touche ; renvoie true si le parent l'a traitée (suggestions de mentions…).
  keyHandler: { type: Function, default: null },
  toolbar: { type: Boolean, default: true },
  // Barre d'outils sous le texte (zone de saisie des messages), avec les emplacements « start » et « end ».
  toolbarBelow: { type: Boolean, default: false },
  autofocus: { type: Boolean, default: false },
});
const emit = defineEmits(['update:modelValue', 'submit', 'escape', 'arrow-up-empty', 'paste-files', 'caret', 'blur', 'focus']);

let current = props.modelValue; // dernier Markdown émis, pour ne pas réécrire l'éditeur inutilement
const linkOpen = ref(false);
const linkUrl = ref('');
const active = ref({});

const isEmpty = () => !current.trim();

// Entrée envoie ; Maj+Entrée : nouvel élément de liste, nouvelle ligne de code ou retour à la ligne.
const Keys = Extension.create({
  name: 'causerieKeys',
  addKeyboardShortcuts() {
    return {
      Enter: ({ editor: e }) => {
        if (e.isActive('codeBlock')) return false; // nouvelle ligne dans le bloc de code
        emit('submit');
        return true;
      },
      'Mod-k': () => {
        toggleLink();
        return true;
      },
      'Mod-Enter': () => {
        emit('submit');
        return true;
      },
      'Shift-Enter': ({ editor: e }) => {
        // Puce vide : on sort de la liste (comme dans un traitement de texte).
        if (e.isActive('listItem') && e.state.selection.$from.parent.content.size === 0) return e.commands.liftListItem('listItem');
        return e.commands.splitListItem('listItem') || e.commands.newlineInCode() || e.commands.splitBlock();
      },
      Escape: () => {
        emit('escape');
        return false;
      },
      ArrowUp: () => {
        if (!isEmpty()) return false;
        // Après la fin du traitement de la touche, sinon cet éditeur reprend le focus.
        setTimeout(() => emit('arrow-up-empty'));
        return true;
      },
    };
  },
});

const editor = useEditor({
  content: markdownToEditorHtml(props.modelValue),
  autofocus: props.autofocus ? 'end' : false,
  extensions: [
    StarterKit.configure({
      heading: { levels: [1, 2, 3] },
      underline: false, // pas de souligné en Markdown
      horizontalRule: false,
      link: { openOnClick: false, autolink: true, linkOnPaste: true, defaultProtocol: 'https', HTMLAttributes: { rel: 'noopener noreferrer', target: null } },
    }),
    Placeholder.configure({ placeholder: () => props.placeholder ?? '' }),
    Keys,
  ],
  editorProps: {
    attributes: { class: 'rich-input message-body', role: 'textbox', 'aria-multiline': 'true', 'aria-label': props.placeholder ?? t('Message') },
    handleKeyDown: (_view, event) => !!props.keyHandler?.(event),
    handlePaste: (_view, event) => {
      const files = event.clipboardData?.files;
      if (files?.length) {
        emit('paste-files', files);
        return true;
      }
      return false;
    },
  },
  onUpdate: ({ editor: e }) => {
    current = docToMarkdown(e.getJSON());
    emit('update:modelValue', current);
    emitCaret(e);
  },
  onSelectionUpdate: ({ editor: e }) => {
    emitCaret(e);
    refreshActive(e);
  },
  onTransaction: ({ editor: e }) => refreshActive(e),
  onBlur: () => emit('blur'),
  onFocus: () => emit('focus'),
});

/** Texte qui précède le curseur dans le bloc courant (pour l'autocomplétion des @mentions). */
function emitCaret(e) {
  const { $from, empty } = e.state.selection;
  if (!empty) return emit('caret', null);
  const before = $from.parent.textBetween(0, $from.parentOffset, undefined, '￼');
  emit('caret', { before, pos: $from.pos });
}

function refreshActive(e) {
  active.value = Object.fromEntries(
    ['bold', 'italic', 'strike', 'code', 'link', 'bulletList', 'orderedList', 'blockquote', 'codeBlock'].map((n) => [n, e.isActive(n)]),
  );
  active.value.heading = e.isActive('heading');
}

// Valeur changée de l'extérieur (envoi, brouillon venu d'un autre appareil, citation…).
watch(() => props.modelValue, (v) => {
  if (!editor.value || v === current) return;
  current = v;
  editor.value.commands.setContent(markdownToEditorHtml(v), { emitUpdate: false });
});

onBeforeUnmount(() => editor.value?.destroy());

const run = (fn) => fn(editor.value.chain().focus()).run();
const TOOLS = [
  { name: 'bold', label: t('Gras (Ctrl+B)'), text: 'B', cls: 'b', act: (c) => c.toggleBold() },
  { name: 'italic', label: t('Italique (Ctrl+I)'), text: 'I', cls: 'i', act: (c) => c.toggleItalic() },
  { name: 'strike', label: t('Barré (Ctrl+Maj+S)'), text: 'S', cls: 's', act: (c) => c.toggleStrike() },
  { name: 'heading', label: t('Titre'), text: 'T', cls: 'h', act: (c) => c.toggleHeading({ level: 1 }) },
  { sep: true },
  { name: 'bulletList', label: t('Liste à puces'), icon: 'listBullet', act: (c) => c.toggleBulletList() },
  { name: 'orderedList', label: t('Liste numérotée'), icon: 'listOrdered', act: (c) => c.toggleOrderedList() },
  { name: 'blockquote', label: t('Citation'), icon: 'quote', act: (c) => c.toggleBlockquote() },
  { sep: true },
  { name: 'code', label: t('Code (Ctrl+E)'), icon: 'code', act: (c) => c.toggleCode() },
  { name: 'codeBlock', label: t('Bloc de code'), icon: 'codeBlock', act: (c) => c.toggleCodeBlock() },
];

function toggleLink() {
  const e = editor.value;
  if (e.isActive('link')) return run((c) => c.extendMarkRange('link').unsetLink());
  linkUrl.value = '';
  linkOpen.value = true;
}
function applyLink() {
  let url = linkUrl.value.trim();
  linkOpen.value = false;
  if (!url) return editor.value.commands.focus();
  if (!/^https?:\/\//i.test(url)) url = `https://${url}`;
  const e = editor.value;
  if (e.state.selection.empty) {
    run((c) => c.insertContent({ type: 'text', text: url, marks: [{ type: 'link', attrs: { href: url } }] }).insertContent(' '));
  } else {
    run((c) => c.extendMarkRange('link').setLink({ href: url }));
  }
}

defineExpose({
  focus: () => editor.value?.commands.focus('end'),
  isFocused: () => !!editor.value?.isFocused,
  insertText: (t) => editor.value?.chain().focus().insertContent(t).run(),
  /** Remplace le texte entre `from` et la position du curseur (mentions). */
  replaceBefore: (length, text) => {
    const e = editor.value;
    const to = e.state.selection.from;
    e.chain().focus().insertContentAt({ from: to - length, to }, text).run();
  },
  clear: () => {
    current = '';
    editor.value?.commands.clearContent(true);
  },
});
</script>

<template>
  <div class="rich-editor" :class="{ 'toolbar-below': toolbarBelow }">
    <EditorContent v-if="toolbarBelow" :editor="editor" />
    <div v-if="toolbar" class="rich-toolbar" @mousedown.prevent>
      <slot name="start" />
      <div class="rich-tools">
        <template v-for="(t, i) in TOOLS" :key="i">
          <span v-if="t.sep" class="sep" />
          <button v-else type="button" :class="[t.cls, { active: active[t.name] }]" :title="t.label" :aria-label="t.label"
            :aria-pressed="!!active[t.name]" @click="run(t.act)">
            <Icon v-if="t.icon" :name="t.icon" :size="16" /><template v-else>{{ t.text }}</template>
          </button>
        </template>
        <button type="button" :class="{ active: active.link }" :title="active.link ? t('Retirer le lien') : t('Lien (Ctrl+K)')" @click="toggleLink">
          <Icon name="link" :size="16" />
        </button>
      </div>
      <slot name="end" />
      <form v-if="linkOpen" class="rich-link" @submit.prevent="applyLink" @mousedown.stop>
        <input v-model="linkUrl" :placeholder="t('Adresse du lien (https://…)')" autofocus @keydown.esc.prevent="linkOpen = false; editor?.commands.focus()" />
        <button class="btn small primary">OK</button>
      </form>
    </div>
    <EditorContent v-if="!toolbarBelow" :editor="editor" />
  </div>
</template>
