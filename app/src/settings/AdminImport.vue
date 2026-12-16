<script setup>
// Imports : Rocket.Chat (export mongodump en .tar), Mattermost (export mmctl en .zip),
// Matrix (export d'un salon par Element, en .zip ou .json).
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { api, getToken, serverUrl, isApp } from '../api.js';
import { toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

const info = ref(null); // Rocket.Chat : tâche, compte rendu, import possible
const other = ref(null); // Mattermost et Matrix : comptes rendus
const uploading = ref(null); // { source, percent }
let timer = null;

async function load() {
  const [r, o] = await Promise.all([
    api.get('/admin/import/rocketchat').catch((e) => toast(e.message)),
    api.get('/admin/import/autres').catch(() => null),
  ]);
  if (!r) return;
  info.value = r;
  other.value = o;
  clearTimeout(timer);
  if (r.job?.running) timer = setTimeout(load, 1500);
}
onMounted(load);
onBeforeUnmount(() => clearTimeout(timer));

const busy = computed(() => !!info.value?.job?.running || uploading.value !== null);
const SOURCES = {
  rocketchat: { name: 'Rocket.Chat', warn: () => t('Les comptes, salons, messages et fichiers de Rocket.Chat seront ajoutés à Causerie.') },
  mattermost: { name: 'Mattermost', warn: () => t('Les comptes, canaux, messages et fichiers de Mattermost seront ajoutés à Causerie.') },
  matrix: { name: 'Matrix', warn: () => t('Un canal privé sera créé avec les messages et les fichiers de ce salon.') },
};
const reports = computed(() => [
  ['rocketchat', info.value?.report],
  ['mattermost', other.value?.reports?.mattermost],
  ['matrix', other.value?.reports?.matrix],
].filter(([, r]) => r).sort((a, b) => b[1].at - a[1].at));

function send(e, source) {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  if (!confirm(`${t('Importer {nom} ?', { nom: file.name })}\n\n${SOURCES[source].warn()}`)) return;
  const xhr = new XMLHttpRequest();
  xhr.open('POST', `${serverUrl()}/api/admin/import/${source}`);
  const token = getToken();
  if (token) xhr.setRequestHeader('Authorization', `Bearer ${token}`);
  xhr.setRequestHeader('Content-Type', 'application/octet-stream');
  xhr.withCredentials = !isApp;
  xhr.upload.onprogress = (ev) => { if (ev.lengthComputable) uploading.value = { source, percent: Math.round((ev.loaded * 100) / ev.total) }; };
  xhr.onload = () => {
    uploading.value = null;
    let data = {};
    try { data = JSON.parse(xhr.responseText); } catch { /* réponse vide */ }
    if (xhr.status >= 400) toast(data.error || t('Erreur {code}', { code: xhr.status }));
    load();
  };
  xhr.onerror = () => { uploading.value = null; toast(t('Envoi interrompu')); };
  uploading.value = { source, percent: 0 };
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
    {{ t("Causerie contient déjà des messages : l'import de Rocket.Chat ou de Mattermost se fait seulement sur un Causerie neuf (voir « Tout effacer » ci-dessus).") }}
  </p>
  <div class="backup-actions">
    <label class="btn" :class="{ disabled: !info?.possible || busy }">
      {{ t('Importer une archive Rocket.Chat…') }}
      <input type="file" accept=".tar,application/x-tar" hidden :disabled="!info?.possible || busy" @change="send($event, 'rocketchat')" />
    </label>
    <span v-if="uploading?.source === 'rocketchat'" class="muted">{{ t('Envoi : {n} %', { n: uploading.percent }) }}</span>
  </div>

  <h4>{{ t('Importer depuis Mattermost') }}</h4>
  <i18n-t keypath="Sur le serveur Mattermost, créez l'export avec {creer} (sur les anciennes versions, ajoutez {pj} pour les fichiers joints), puis récupérez l'archive .zip avec {telecharger}. Sont repris : comptes, canaux publics et privés avec leurs membres, messages directs et de groupe, messages, fils, réactions, épingles et fichiers joints. Mattermost n'exporte pas les mots de passe : chacun passe ensuite par « Mot de passe oublié », par le SSO, ou reçoit un mot de passe de l'administrateur. Votre compte est relié au compte Mattermost qui porte le même identifiant." tag="p" scope="global" class="muted small">
    <template #creer><code>mmctl export create</code></template>
    <template #pj><code>--attachments</code></template>
    <template #telecharger><code>mmctl export download</code></template>
  </i18n-t>
  <div class="backup-actions">
    <label class="btn" :class="{ disabled: !info?.possible || busy }">
      {{ t('Importer une archive Mattermost…') }}
      <input type="file" accept=".zip,application/zip" hidden :disabled="!info?.possible || busy" @change="send($event, 'mattermost')" />
    </label>
    <span v-if="uploading?.source === 'mattermost'" class="muted">{{ t('Envoi : {n} %', { n: uploading.percent }) }}</span>
  </div>

  <h4>{{ t('Importer un salon Matrix (Element)') }}</h4>
  <i18n-t keypath="Dans Element (ordinateur ou navigateur), ouvrez le salon, puis « Informations du salon » → {menu} : format {format}, messages « Depuis le début », et cochez {pj}. Déposez ici le fichier .zip obtenu (ou le .json seul, sans les pièces jointes). Chaque import crée un canal privé dont vous êtes propriétaire : il peut se faire sur un Causerie déjà utilisé, et importer deux fois le même salon crée deux canaux. Chaque personne est reliée au compte Causerie qui porte le même identifiant ({exemple} donne {identifiant}) ; sinon un compte sans mot de passe est créé. Element a déjà déchiffré les messages ; il limite la taille d'un export (réglable dans sa fenêtre d'export)." tag="p" scope="global" class="muted small">
    <template #menu><strong>{{ t('Exporter la discussion') }}</strong></template>
    <template #format><strong>JSON</strong></template>
    <template #pj><strong>{{ t('Inclure les pièces jointes') }}</strong></template>
    <template #exemple><code>@marie.durand:matrix.org</code></template>
    <template #identifiant><code>marie.durand</code></template>
  </i18n-t>
  <div class="backup-actions">
    <label class="btn" :class="{ disabled: busy }">
      {{ t('Importer un export Element…') }}
      <input type="file" accept=".zip,.json,.tar,application/zip,application/json" hidden :disabled="busy" @change="send($event, 'matrix')" />
    </label>
    <span v-if="uploading?.source === 'matrix'" class="muted">{{ t('Envoi : {n} %', { n: uploading.percent }) }}</span>
  </div>

  <i18n-t v-if="info?.job?.kind === 'import'" keypath="{nom} : {valeur}" tag="p" scope="global" class="job-status" :class="{ failed: info.job.error }">
    <template #nom><strong>{{ t('Import') }}</strong></template>
    <template #valeur>{{ info.job.running ? info.job.step + '…' : info.job.error ? t('échec, rien n\'a été importé — {erreur}', { erreur: info.job.error }) : info.job.step }}</template>
  </i18n-t>
  <div v-for="[source, report] in reports" :key="source" class="import-report">
    <p><strong>{{ t('Dernier import {source}', { source: SOURCES[source].name }) }}</strong> ({{ formatDateTime(report.at) }})</p>
    <ul>
      <li v-if="source === 'rocketchat'">{{ report.users.linked.length
        ? t('{n} comptes créés, dont {mdp} avec leur mot de passe ; reliés à un compte existant : {liste}', { n: report.users.created, mdp: report.users.withPassword, liste: report.users.linked.join(', ') })
        : t('{n} comptes créés, dont {mdp} avec leur mot de passe', { n: report.users.created, mdp: report.users.withPassword }) }}</li>
      <li v-else>{{ report.users.linked.length
        ? t('{n} comptes créés, sans mot de passe ; reliés à un compte existant : {liste}', { n: report.users.created, liste: report.users.linked.join(', ') })
        : t('{n} comptes créés, sans mot de passe', { n: report.users.created }) }}</li>
      <li>{{ report.rooms.merged
        ? t('{n} canaux et groupes, {directes} conversations directes ; {fusionnes} fusionnés avec un canal existant', { n: report.rooms.created, directes: report.rooms.dms, fusionnes: report.rooms.merged })
        : t('{n} canaux et groupes, {directes} conversations directes', { n: report.rooms.created, directes: report.rooms.dms }) }}</li>
      <li>{{ t('{n} messages ({fils} réponses en fil, {reactions} réactions) ; {systeme} messages système ignorés', { n: report.messages.imported, fils: report.messages.threads, reactions: report.messages.reactions, systeme: report.messages.system }) }}</li>
      <li>{{ report.files.missing
        ? t('{n} fichiers joints ; {manquants} non récupérés', { n: report.files.imported, manquants: report.files.missing })
        : t('{n} fichiers joints', { n: report.files.imported }) }}</li>
    </ul>
    <details v-if="report.warnings.length">
      <summary>{{ t('{n} remarque | {n} remarques', report.warnings.length) }}</summary>
      <ul><li v-for="w in report.warnings" :key="w">{{ w }}</li></ul>
    </details>
    <p v-if="source === 'rocketchat'" class="muted small">{{ t("Les comptes sans mot de passe dans Rocket.Chat (LDAP, connexion externe) en reçoivent un par « Mot de passe oublié » (adresse email confirmée) ou par l'administrateur.") }}</p>
    <p v-else-if="source === 'mattermost'" class="muted small">{{ t("Les comptes créés n'ont pas de mot de passe : « Mot de passe oublié » leur en donne un (leur adresse email Mattermost est reprise), sinon le SSO ou l'administrateur.") }}</p>
    <p v-else class="muted small">{{ t("Les comptes créés n'ont ni mot de passe ni adresse email : donnez-leur un mot de passe dans « Comptes ».") }}</p>
  </div>
</template>
