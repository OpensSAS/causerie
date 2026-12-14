<script setup>
/** Appels audio et vidéo : serveur Jitsi utilisé. */
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';
import { t } from '../i18n.js';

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
    toast(t('Réglages enregistrés'), 'info');
    form.appSecret = '';
  }
}
</script>

<template>
  <p v-if="!s" class="muted">{{ t('Chargement…') }}</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <i18n-t keypath="Les appels passent par {jitsi}, un logiciel libre de visioconférence : le service public gratuit {url}, ou votre propre serveur Jitsi. Causerie crée pour chaque appel une salle impossible à deviner et l’annonce dans la conversation." tag="p" class="muted small" scope="global">
      <template #jitsi><strong>Jitsi Meet</strong></template>
      <template #url><code>https://meet.jit.si</code></template>
    </i18n-t>
    <label class="check"><input v-model="form.enabled" type="checkbox" /> {{ t('Proposer les appels audio et vidéo') }}</label>
    <label>{{ t('Adresse du serveur Jitsi') }}<input v-model="form.baseUrl" placeholder="https://meet.jit.si" /></label>
    <details>
      <summary>{{ t('Serveur Jitsi protégé par jeton (JWT)') }}</summary>
      <i18n-t keypath="Si votre Jitsi n’accepte que les personnes munies d’un jeton, indiquez l’identifiant et le secret de l’application ({id} et {secret} côté Jitsi). Causerie signe alors un jeton au nom de chaque participant. Laissez vide pour meet.jit.si." tag="p" class="muted small" scope="global">
        <template #id><code>app_id</code></template>
        <template #secret><code>app_secret</code></template>
      </i18n-t>
      <label>{{ t('Identifiant de l’application') }}<input v-model="form.appId" autocomplete="off" /></label>
      <label>{{ t('Secret') }}<input v-model="form.appSecret" type="password" autocomplete="new-password"
        :placeholder="s.hasSecret ? t('Enregistré — laisser vide pour le garder') : ''" /></label>
    </details>
    <div class="form-actions"><button class="btn primary">{{ t('Enregistrer') }}</button></div>
  </form>
</template>
