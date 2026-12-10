<script setup>
/** Appels audio et vidéo : serveur Jitsi utilisé. */
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';

const s = ref(null);
const form = reactive({ enabled: true, baseUrl: '', appId: '', appSecret: '' });
async function load() {
  await attempt(async () => {
    s.value = await api.get('/admin/calls');
    Object.assign(form, s.value, { appSecret: '' });
  });
}
onMounted(load);
async function save() {
  const body = { enabled: form.enabled, baseUrl: form.baseUrl, appId: form.appId };
  if (form.appSecret || !form.appId) body.appSecret = form.appSecret;
  const ok = await attempt(async () => {
    s.value = await api.put('/admin/calls', body);
    return true;
  });
  if (ok) {
    toast('Réglages enregistrés', 'info');
    form.appSecret = '';
  }
}
</script>

<template>
  <p v-if="!s" class="muted">Chargement…</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <p class="muted small">Les appels passent par <strong>Jitsi Meet</strong>, un logiciel libre de visioconférence :
      le service public gratuit <code>https://meet.jit.si</code>, ou votre propre serveur Jitsi.
      Causerie crée pour chaque appel une salle impossible à deviner et l’annonce dans la conversation.</p>
    <label class="check"><input v-model="form.enabled" type="checkbox" /> Proposer les appels audio et vidéo</label>
    <label>Adresse du serveur Jitsi<input v-model="form.baseUrl" placeholder="https://meet.jit.si" /></label>
    <details>
      <summary>Serveur Jitsi protégé par jeton (JWT)</summary>
      <p class="muted small">Si votre Jitsi n’accepte que les personnes munies d’un jeton, indiquez l’identifiant et le secret
        de l’application (<code>app_id</code> et <code>app_secret</code> côté Jitsi). Causerie signe alors un jeton
        au nom de chaque participant. Laissez vide pour meet.jit.si.</p>
      <label>Identifiant de l’application<input v-model="form.appId" autocomplete="off" /></label>
      <label>Secret<input v-model="form.appSecret" type="password" autocomplete="new-password"
        :placeholder="s.hasSecret ? 'Enregistré — laisser vide pour le garder' : ''" /></label>
    </details>
    <div class="form-actions"><button class="btn primary">Enregistrer</button></div>
  </form>
</template>
