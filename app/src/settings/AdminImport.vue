<script setup>
// Import depuis Rocket.Chat : l'export de sa base MongoDB (mongodump), en archive .tar.
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { api, getToken, serverUrl, isApp } from '../api.js';
import { toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

const info = ref(null);
const uploading = ref(null);
let timer = null;

async function load() {
  const r = await api.get('/admin/import/rocketchat').catch((e) => toast(e.message));
  if (!r) return;
  info.value = r;
  clearTimeout(timer);
  if (r.job?.running) timer = setTimeout(load, 1500);
}
onMounted(load);
onBeforeUnmount(() => clearTimeout(timer));

function send(e) {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  if (!confirm(`${t('Importer {nom} ?', { nom: file.name })}\n\n${t('Les comptes, salons, messages et fichiers de Rocket.Chat seront ajoutés à Causerie.')}`)) return;
  const xhr = new XMLHttpRequest();
  xhr.open('POST', `${serverUrl()}/api/admin/import/rocketchat`);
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
    load();
  };
  xhr.onerror = () => { uploading.value = null; toast(t('Envoi interrompu')); };
  uploading.value = 0;
  xhr.send(file);
}
</script>

<template>
  <h4>{{ t('Importer depuis Rocket.Chat') }}</h4>
  <i18n-t keypath="Sur le serveur Rocket.Chat, exportez la base avec {dump} (sans {gzip}), puis mettez le dossier dans une archive : {tar}. Sont repris : comptes (avec leurs mots de passe), canaux, groupes privés, messages directs, messages, fils, réactions, épingles, favoris et fichiers joints rangés dans la base (stockage « GridFS », celui par défaut). Les fichiers rangés ailleurs (disque, S3) sont signalés « fichier non récupéré ». Votre compte est relié au compte Rocket.Chat qui porte le même identifiant." tag="p" scope="global" class="muted small">
    <template #dump><code>mongodump --db rocketchat --out export</code></template>
    <template #gzip><code>--gzip</code></template>
    <template #tar><code>tar -cf rocketchat.tar export</code></template>
  </i18n-t>
  <p v-if="info && !info.possible && !info.job?.running" class="notice">
    {{ t("Causerie contient déjà des messages : l'import se fait seulement sur un Causerie neuf.") }}
  </p>
  <div class="backup-actions">
    <label class="btn" :class="{ disabled: !info?.possible || info?.job?.running || uploading !== null }">
      {{ t('Importer une archive Rocket.Chat…') }}
      <input type="file" accept=".tar,application/x-tar" hidden :disabled="!info?.possible || uploading !== null" @change="send" />
    </label>
    <span v-if="uploading !== null" class="muted">{{ t('Envoi : {n} %', { n: uploading }) }}</span>
  </div>
  <i18n-t v-if="info?.job?.kind === 'import'" keypath="{nom} : {valeur}" tag="p" scope="global" class="job-status" :class="{ failed: info.job.error }">
    <template #nom><strong>{{ t('Import') }}</strong></template>
    <template #valeur>{{ info.job.running ? info.job.step + '…' : info.job.error ? t('échec — {erreur}', { erreur: info.job.error }) : info.job.step }}</template>
  </i18n-t>
  <div v-if="info?.report" class="import-report">
    <p><strong>{{ t('Dernier import') }}</strong> ({{ formatDateTime(info.report.at) }})</p>
    <ul>
      <li>{{ info.report.users.linked.length
        ? t('{n} comptes créés, dont {mdp} avec leur mot de passe ; reliés à un compte existant : {liste}', { n: info.report.users.created, mdp: info.report.users.withPassword, liste: info.report.users.linked.join(', ') })
        : t('{n} comptes créés, dont {mdp} avec leur mot de passe', { n: info.report.users.created, mdp: info.report.users.withPassword }) }}</li>
      <li>{{ info.report.rooms.merged
        ? t('{n} canaux et groupes, {directes} conversations directes ; {fusionnes} fusionnés avec un canal existant', { n: info.report.rooms.created, directes: info.report.rooms.dms, fusionnes: info.report.rooms.merged })
        : t('{n} canaux et groupes, {directes} conversations directes', { n: info.report.rooms.created, directes: info.report.rooms.dms }) }}</li>
      <li>{{ t('{n} messages ({fils} réponses en fil, {reactions} réactions) ; {systeme} messages système ignorés', { n: info.report.messages.imported, fils: info.report.messages.threads, reactions: info.report.messages.reactions, systeme: info.report.messages.system }) }}</li>
      <li>{{ info.report.files.missing
        ? t('{n} fichiers joints ; {manquants} non récupérés', { n: info.report.files.imported, manquants: info.report.files.missing })
        : t('{n} fichiers joints', { n: info.report.files.imported }) }}</li>
    </ul>
    <details v-if="info.report.warnings.length">
      <summary>{{ t('{n} remarque | {n} remarques', info.report.warnings.length) }}</summary>
      <ul><li v-for="w in info.report.warnings" :key="w">{{ w }}</li></ul>
    </details>
    <p class="muted small">{{ t("Les comptes sans mot de passe dans Rocket.Chat (LDAP, connexion externe) en reçoivent un par « Mot de passe oublié » (adresse email confirmée) ou par l'administrateur.") }}</p>
  </div>
</template>
