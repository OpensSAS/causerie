<script setup>
// Import depuis Rocket.Chat : l'export de sa base MongoDB (mongodump), en archive .tar.
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { api, getToken, serverUrl, isApp } from '../api.js';
import { toast } from '../store.js';
import { formatDateTime } from '../format.js';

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
  if (!confirm(`Importer ${file.name} ?\n\nLes comptes, salons, messages et fichiers de Rocket.Chat seront ajoutés à Causerie.`)) return;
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
    if (xhr.status >= 400) toast(data.error || `Erreur ${xhr.status}`);
    load();
  };
  xhr.onerror = () => { uploading.value = null; toast('Envoi interrompu'); };
  uploading.value = 0;
  xhr.send(file);
}
</script>

<template>
  <h4>Importer depuis Rocket.Chat</h4>
  <p class="muted small">
    Sur le serveur Rocket.Chat, exportez la base avec <code>mongodump --db rocketchat --out export</code>
    (sans <code>--gzip</code>), puis mettez le dossier dans une archive : <code>tar -cf rocketchat.tar export</code>.
    Sont repris : comptes (avec leurs mots de passe), canaux, groupes privés, messages directs, messages, fils,
    réactions, épingles, favoris et fichiers joints rangés dans la base (stockage « GridFS », celui par défaut).
    Les fichiers rangés ailleurs (disque, S3) sont signalés « fichier non récupéré ». Votre compte est relié au compte
    Rocket.Chat qui porte le même identifiant.
  </p>
  <p v-if="info && !info.possible && !info.job?.running" class="notice">
    Causerie contient déjà des messages : l'import se fait seulement sur un Causerie neuf.
  </p>
  <div class="backup-actions">
    <label class="btn" :class="{ disabled: !info?.possible || info?.job?.running || uploading !== null }">
      Importer une archive Rocket.Chat…
      <input type="file" accept=".tar,application/x-tar" hidden :disabled="!info?.possible || uploading !== null" @change="send" />
    </label>
    <span v-if="uploading !== null" class="muted">Envoi : {{ uploading }} %</span>
  </div>
  <p v-if="info?.job?.kind === 'import'" class="job-status" :class="{ failed: info.job.error }">
    <strong>Import</strong> :
    {{ info.job.running ? info.job.step + '…' : info.job.error ? 'échec — ' + info.job.error : info.job.step }}
  </p>
  <div v-if="info?.report" class="import-report">
    <p><strong>Dernier import</strong> ({{ formatDateTime(info.report.at) }})</p>
    <ul>
      <li>{{ info.report.users.created }} comptes créés, dont {{ info.report.users.withPassword }} avec leur mot de passe
        <template v-if="info.report.users.linked.length"> ; reliés à un compte existant : {{ info.report.users.linked.join(', ') }}</template></li>
      <li>{{ info.report.rooms.created }} canaux et groupes, {{ info.report.rooms.dms }} conversations directes
        <template v-if="info.report.rooms.merged"> ; {{ info.report.rooms.merged }} fusionnés avec un canal existant</template></li>
      <li>{{ info.report.messages.imported }} messages ({{ info.report.messages.threads }} réponses en fil,
        {{ info.report.messages.reactions }} réactions) ; {{ info.report.messages.system }} messages système ignorés</li>
      <li>{{ info.report.files.imported }} fichiers joints<template v-if="info.report.files.missing"> ;
        {{ info.report.files.missing }} non récupérés</template></li>
    </ul>
    <details v-if="info.report.warnings.length">
      <summary>{{ info.report.warnings.length }} remarque{{ info.report.warnings.length > 1 ? 's' : '' }}</summary>
      <ul><li v-for="w in info.report.warnings" :key="w">{{ w }}</li></ul>
    </details>
    <p class="muted small">Les comptes sans mot de passe dans Rocket.Chat (LDAP, connexion externe) en reçoivent un par
      « Mot de passe oublié » (adresse email confirmée) ou par l'administrateur.</p>
  </div>
</template>
