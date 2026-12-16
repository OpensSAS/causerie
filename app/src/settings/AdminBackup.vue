<script setup>
// Sauvegarde, restauration (déménagement entre serveurs) et export RGPD.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { api, absolute, getToken, serverUrl, isApp } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime, formatSize } from '../format.js';
import { openExternal } from '../native.js';
import { t } from '../i18n.js';
import AdminImport from './AdminImport.vue';

const backups = ref(null);
const job = ref(null);
const uploading = ref(null); // pourcentage
const exportKind = ref('room');
const exportId = ref('');
const users = ref([]);
let timer = null;

const rooms = computed(() => Object.values(state.rooms).sort((a, b) => (a.name ?? '').localeCompare(b.name ?? '')));

async function load() {
  const r = await api.get('/admin/backups').catch((e) => toast(e.message));
  if (!r) return;
  backups.value = r.backups;
  const was = job.value?.running;
  job.value = r.job;
  if (was && !r.job?.running && r.job?.error) toast(r.job.error);
  clearTimeout(timer);
  if (r.job?.running) timer = setTimeout(load, 1500);
}
onMounted(() => {
  load();
  api.get('/admin/users').then((r) => (users.value = r.users)).catch(() => {});
});
onBeforeUnmount(() => clearTimeout(timer));

const busy = computed(() => !!job.value?.running);

async function backupNow() {
  await attempt(() => api.post('/admin/backups'));
  load();
}

async function download(b) {
  await attempt(async () => {
    const { url } = await api.get(`/admin/backups/${encodeURIComponent(b.name)}/link`);
    openLink(url);
  });
}

function openLink(url) {
  openExternal(isApp ? absolute(url) : url);
}

async function remove(b) {
  if (!confirm(t("Supprimer l'archive {nom} ?", { nom: b.name }))) return;
  await attempt(() => api.del(`/admin/backups/${encodeURIComponent(b.name)}`));
  load();
}

async function restore(b) {
  const typed = prompt(
    `${t('Restaurer {nom} ?', { nom: b.name })}\n\n${t("TOUTES les données actuelles (comptes, canaux, messages, fichiers) seront remplacées par celles de l'archive. Tout le monde sera déconnecté.")}`
    + `\n\n${t('Tapez RESTAURER pour confirmer :')}`,
  );
  if (typed === null) return;
  await attempt(() => api.post(`/admin/backups/${encodeURIComponent(b.name)}/restore`, { confirm: typed.trim() }));
  load();
}

// Envoi d'une archive venant d'un autre serveur, avec la progression (XMLHttpRequest la fournit, fetch non).
function upload(e) {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  const xhr = new XMLHttpRequest();
  xhr.open('POST', `${serverUrl()}/api/admin/backups/upload`);
  const token = getToken();
  if (token) xhr.setRequestHeader('Authorization', `Bearer ${token}`);
  xhr.setRequestHeader('Content-Type', 'application/x-tar');
  xhr.withCredentials = !isApp;
  xhr.upload.onprogress = (ev) => { if (ev.lengthComputable) uploading.value = Math.round((ev.loaded * 100) / ev.total); };
  xhr.onload = () => {
    uploading.value = null;
    let data = {};
    try { data = JSON.parse(xhr.responseText); } catch { /* réponse vide */ }
    if (xhr.status >= 400) toast(data.error || t('Erreur {code}', { code: xhr.status }));
    else toast(t('Archive déposée : vous pouvez la restaurer'), 'info');
    load();
  };
  xhr.onerror = () => { uploading.value = null; toast(t('Envoi interrompu')); };
  uploading.value = 0;
  xhr.send(file);
}

// Tout effacer : choix de l'étendue, sauvegarde préalable et mot à taper, sur la page même.
const wipeMode = ref('conversations');
const wipeBackup = ref(true);
const wipeConfirm = ref('');
async function wipe() {
  await attempt(async () => {
    await api.post('/admin/wipe', { mode: wipeMode.value, confirm: wipeConfirm.value.trim(), backupFirst: wipeBackup.value });
    wipeConfirm.value = '';
    toast(t('Effacement lancé : suivez son avancement en haut de cette page'), 'info');
  });
  load();
}

async function exportData() {
  if (!exportId.value) return;
  await attempt(async () => {
    const r = await api.post('/admin/exports', { kind: exportKind.value, id: Number(exportId.value) });
    openLink(r.url);
    toast(t('Export prêt ({taille})', { taille: formatSize(r.size) }), 'info');
  });
}
</script>

<template>
  <h4>{{ t('Sauvegarde') }}</h4>
  <i18n-t keypath="L'archive (.tar) contient toute la base de données, les fichiers joints et les photos de profil. Elle contient aussi des secrets (empreintes des mots de passe, secret SSO, jetons des webhooks et des bots) : rangez-la en lieu sûr. Elle est gardée sur le serveur, dans {dossier} ; téléchargez-la pour l'avoir ailleurs." tag="p" scope="global" class="muted small">
    <template #dossier><code>DATA_DIR/backups</code></template>
  </i18n-t>
  <div class="backup-actions">
    <button class="btn primary" :disabled="busy" @click="backupNow">{{ t('Sauvegarder maintenant') }}</button>
    <label class="btn" :class="{ disabled: busy || uploading !== null }">
      {{ t('Déposer une archive…') }}
      <input type="file" accept=".tar,application/x-tar" hidden :disabled="busy || uploading !== null" @change="upload" />
    </label>
    <span v-if="uploading !== null" class="muted">{{ t('Envoi : {n} %', { n: uploading }) }}</span>
  </div>
  <i18n-t v-if="job" keypath="{nom} : {valeur}" tag="p" scope="global" class="job-status" :class="{ failed: job.error }">
    <template #nom><strong>{{ { backup: t('Sauvegarde'), restore: t('Restauration'), import: t('Import Rocket.Chat'), wipe: t('Effacement') }[job.kind] ?? job.kind }}</strong></template>
    <template #valeur>{{ job.running ? job.step + '…' : job.error ? t('échec — {erreur}', { erreur: job.error }) : job.step }}</template>
  </i18n-t>

  <p v-if="backups && !backups.length" class="muted">{{ t('Aucune archive.') }}</p>
  <table v-else class="admin-table">
    <thead><tr><th>{{ t('Archive') }}</th><th>{{ t('Date') }}</th><th>{{ t('Taille') }}</th><th /></tr></thead>
    <tbody>
      <tr v-for="b in backups ?? []" :key="b.name">
        <td><code>{{ b.name }}</code></td>
        <td>{{ formatDateTime(b.createdAt) }}</td>
        <td>{{ formatSize(b.size) }}</td>
        <td class="row-actions">
          <button class="btn small" @click="download(b)">{{ t('Télécharger') }}</button>
          <button class="btn small" :disabled="busy" @click="restore(b)">{{ t('Restaurer') }}</button>
          <button class="btn small danger" :disabled="busy" @click="remove(b)">{{ t('Supprimer') }}</button>
        </td>
      </tr>
    </tbody>
  </table>
  <i18n-t keypath="{action} Causerie (par exemple d'un serveur à Coolify) : sauvegardez et téléchargez l'archive ici, installez la {version} de Causerie sur le nouveau serveur, créez-y le premier compte, déposez l'archive puis restaurez-la. Les comptes et mots de passe de l'ancien serveur reviennent." tag="p" scope="global" class="muted small">
    <template #action><strong>{{ t('Déménager') }}</strong></template>
    <template #version><em>{{ t('même version') }}</em></template>
  </i18n-t>

  <h4>{{ t('Export (RGPD)') }}</h4>
  <form class="form inline-form" @submit.prevent="exportData">
    <select v-model="exportKind" :aria-label="t('Quoi exporter')" @change="exportId = ''">
      <option value="room">{{ t('Un canal ou une conversation') }}</option>
      <option value="user">{{ t('Un compte') }}</option>
    </select>
    <select v-model="exportId" required :aria-label="t('Lequel')">
      <option value="" disabled>{{ t('Choisir…') }}</option>
      <template v-if="exportKind === 'room'">
        <option v-for="r in rooms" :key="r.id" :value="r.id">{{ r.type === 'dm' ? r.name : '#' + r.name }}</option>
      </template>
      <template v-else>
        <option v-for="u in users" :key="u.id" :value="u.id">{{ u.displayName }} (@{{ u.username }})</option>
      </template>
    </select>
    <button class="btn primary">{{ t('Exporter en JSON') }}</button>
  </form>
  <p class="muted small">
    {{ t("Canal : membres et tous les messages, fils compris. Compte : profil, préférences, salons, messages écrits et réactions. Les fichiers joints sont listés (nom, taille) mais pas inclus. L'export est effacé du serveur au bout d'un jour. Seuls les canaux dont vous êtes membre apparaissent dans la liste.") }}
  </p>

  <h4>{{ t('Tout effacer') }}</h4>
  <p class="muted small">{{ t("Pour repartir d'un Causerie vide, par exemple avant un import depuis Rocket.Chat, Mattermost ou Matrix. Sans sauvegarde, l'effacement est définitif.") }}</p>
  <form class="form wipe-form" @submit.prevent="wipe">
    <fieldset class="consent-choices">
      <label class="consent-choice">
        <input v-model="wipeMode" type="radio" value="conversations" />
        <span><strong>{{ t('Les conversations') }}</strong><br />
          <span class="muted small">{{ t('Canaux, messages directs, messages et fichiers joints. Les comptes, les équipes et les réglages restent.') }}</span></span>
      </label>
      <label class="consent-choice">
        <input v-model="wipeMode" type="radio" value="comptes" />
        <span><strong>{{ t('Les conversations et les comptes') }}</strong><br />
          <span class="muted small">{{ t('En plus : tous les comptes sauf le vôtre, les équipes et les invitations. Les réglages (SSO, emails, apparence) restent.') }}</span></span>
      </label>
      <label class="consent-choice">
        <input v-model="wipeMode" type="radio" value="tout" />
        <span><strong>{{ t('Absolument tout') }}</strong><br />
          <span class="muted small">{{ t('Retour à un Causerie neuf : votre compte et tous les réglages disparaissent aussi. Le premier compte créé ensuite devient administrateur.') }}</span></span>
      </label>
    </fieldset>
    <label class="check"><input v-model="wipeBackup" type="checkbox" /> {{ t("Faire d'abord une sauvegarde complète (recommandé)") }}</label>
    <label>{{ t('Tapez EFFACER pour confirmer') }}
      <input v-model="wipeConfirm" type="text" autocomplete="off" spellcheck="false" />
    </label>
    <div class="form-actions">
      <button class="btn danger" :disabled="busy || wipeConfirm.trim() !== 'EFFACER'">{{ t('Effacer') }}</button>
    </div>
  </form>

  <AdminImport />
</template>
