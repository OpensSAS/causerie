<script setup>
/** Modèles des emails : objet, page HTML complète et version texte, avec aperçu et envoi d'essai. */
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { t, ts } from '../i18n.js';

const templates = ref(null);
const kind = ref('verify');
const draft = reactive({ subject: '', html: '', text: '' });
const part = ref('html'); // partie en cours d'édition : html ou text
const preview = ref(null); // { subject, html, text } rempli avec des valeurs d'exemple
const testTo = ref(state.me.email ?? '');
const testing = ref(false);
const testResult = ref(null);
const editor = ref(null);

const current = computed(() => templates.value?.find((x) => x.kind === kind.value));
const dirty = computed(() => current.value && ['subject', 'html', 'text'].some((k) => draft[k] !== current.value[k]));

onMounted(() => attempt(async () => {
  templates.value = (await api.get('/admin/mail/templates')).templates;
  show(kind.value);
}));

/** Change d'email, après accord s'il reste des modifications non enregistrées. */
function open(k) {
  if (k === kind.value) return;
  if (dirty.value && !confirm(t('Abandonner les modifications non enregistrées de ce modèle ?'))) return;
  show(k);
}

function show(k) {
  kind.value = k;
  const tpl = templates.value.find((x) => x.kind === k);
  Object.assign(draft, { subject: tpl.subject, html: tpl.html, text: tpl.text });
  testResult.value = null;
}

// Aperçu : rempli par le serveur avec des valeurs d'exemple, peu après la dernière frappe.
let timer;
watch(() => [kind.value, draft.subject, draft.html, draft.text], () => {
  clearTimeout(timer);
  const k = kind.value;
  timer = setTimeout(async () => {
    const r = await api.post(`/admin/mail/templates/${k}/preview`, { ...draft }).catch(() => null);
    if (r && k === kind.value) preview.value = r;
  }, 400);
});

/** Insère {{variable}} à l'endroit du curseur, dans la partie en cours d'édition. */
function insert(name) {
  const el = editor.value;
  const token = `{{${name}}}`;
  const start = el?.selectionStart ?? draft[part.value].length;
  const end = el?.selectionEnd ?? start;
  draft[part.value] = draft[part.value].slice(0, start) + token + draft[part.value].slice(end);
  requestAnimationFrame(() => {
    el?.focus();
    el?.setSelectionRange(start + token.length, start + token.length);
  });
}

async function save() {
  const ok = await attempt(async () => {
    await api.put(`/admin/mail/templates/${kind.value}`, { ...draft });
    Object.assign(current.value, { ...draft, custom: true });
    return true;
  });
  if (ok) toast(t('Modèle enregistré'), 'info');
}

async function reset() {
  if (!confirm(t("Revenir au modèle d'origine pour « {nom} » ? Votre version sera effacée.", { nom: ts(current.value.label) }))) return;
  await attempt(async () => {
    const original = await api.del(`/admin/mail/templates/${kind.value}`);
    Object.assign(current.value, { ...original, custom: false });
    Object.assign(draft, original);
    toast(t("Modèle d'origine rétabli"), 'info');
  });
}

async function test() {
  testing.value = true;
  testResult.value = null;
  await attempt(async () => (testResult.value = await api.post(`/admin/mail/templates/${kind.value}/test`, { ...draft, to: testTo.value })));
  testing.value = false;
}
</script>

<template>
  <p v-if="!templates" class="muted">{{ t('Chargement…') }}</p>
  <template v-else>
    <section class="settings-card form">
      <p class="muted small">{{ t("Chaque email a son modèle : l'objet, la page HTML entière et la version texte (lue par les messageries qui n'affichent pas le HTML). Les variables entre accolades sont remplacées à l'envoi.") }}</p>
      <div class="segmented" role="tablist" :aria-label="t('Email à modifier')">
        <button v-for="tpl in templates" :key="tpl.kind" type="button" role="tab" :aria-selected="kind === tpl.kind"
          :class="{ active: kind === tpl.kind }" @click="open(tpl.kind)">
          {{ ts(tpl.label) }}<span v-if="tpl.custom" class="tpl-custom" :title="t('Modèle modifié')"> ●</span>
        </button>
      </div>
      <p class="muted small">{{ ts(current.description) }}
        {{ current.custom ? t('Vous utilisez votre propre version.') : t("Vous utilisez le modèle d'origine.") }}</p>
    </section>

    <form class="settings-card form" @submit.prevent="save">
      <label>{{ t('Objet') }}<input v-model="draft.subject" maxlength="200" required /></label>

      <div class="tpl-vars">
        <span class="muted small">{{ t('Variables (cliquer pour insérer) :') }}</span>
        <button v-for="v in current.variables" :key="v.name" type="button" class="tpl-var" :title="ts(v.description)" @click="insert(v.name)">
          <code v-text="'{{' + v.name + '}}'" />
        </button>
      </div>
      <ul class="tpl-var-help muted small">
        <i18n-t v-for="v in current.variables" :key="v.name" keypath="{nom} : {valeur}" tag="li" scope="global">
          <template #nom><code v-text="'{{' + v.name + '}}'" /></template>
          <template #valeur>{{ ts(v.description) }}</template>
        </i18n-t>
      </ul>

      <div class="segmented tpl-parts" role="tablist" :aria-label="t('Partie du modèle')">
        <button type="button" role="tab" :aria-selected="part === 'html'" :class="{ active: part === 'html' }" @click="part = 'html'">HTML</button>
        <button type="button" role="tab" :aria-selected="part === 'text'" :class="{ active: part === 'text' }" @click="part = 'text'">{{ t('Version texte') }}</button>
      </div>
      <textarea ref="editor" v-model="draft[part]" class="tpl-editor" :rows="part === 'html' ? 18 : 10" spellcheck="false"
        :aria-label="part === 'html' ? t('HTML du modèle') : t('Version texte du modèle')" required></textarea>

      <div class="form-actions">
        <button type="button" class="btn" :disabled="!current.custom" @click="reset">{{ t("Revenir au modèle d'origine") }}</button>
        <button class="btn primary" :disabled="!dirty">{{ t('Enregistrer') }}</button>
      </div>
    </form>

    <section class="settings-card form">
      <h4>{{ t('Aperçu') }}</h4>
      <p class="muted small">{{ t("Avec des valeurs d'exemple. L'aperçu suit ce que vous tapez, même avant d'enregistrer.") }}</p>
      <template v-if="preview">
        <p class="tpl-subject"><span class="muted">{{ t('Objet :') }}</span> {{ preview.subject }}</p>
        <iframe v-if="part === 'html'" class="tpl-preview" sandbox="" :srcdoc="preview.html" :title="t('Aperçu de l\'email')"></iframe>
        <pre v-else class="tpl-preview-text">{{ preview.text }}</pre>
      </template>
      <form class="inline-form" @submit.prevent="test">
        <input v-model="testTo" type="email" :placeholder="t('Adresse du destinataire')" :aria-label="t('Adresse du destinataire')" required />
        <button class="btn" :disabled="testing">{{ testing ? t('Envoi…') : t('Envoyer cet aperçu par email') }}</button>
      </form>
      <p v-if="testResult?.ok" class="muted">{{ t('Email envoyé : vérifiez la boîte de réception (et les indésirables).') }}</p>
      <p v-else-if="testResult" class="form-error">{{ t('Échec : {erreur}', { erreur: testResult.error }) }}</p>
    </section>
  </template>
</template>
