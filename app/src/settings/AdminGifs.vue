<script setup>
/** GIF animés : fournisseur (Giphy ou Klipy) et clé. */
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';
import { t } from '../i18n.js';

const loaded = ref(false);
const form = reactive({ provider: '', apiKey: '', filter: 'strict' });
onMounted(() => attempt(async () => {
  Object.assign(form, await api.get('/admin/gifs'));
  loaded.value = true;
}));
async function save() {
  const ok = await attempt(async () => {
    Object.assign(form, await api.put('/admin/gifs', { ...form, apiKey: form.provider ? form.apiKey : '' }));
    return true;
  });
  if (ok) toast(form.provider ? t('Réglages enregistrés : le bouton GIF apparaît dans la zone de saisie') : t('Réglages enregistrés : les GIF sont désactivés'), 'info');
}
</script>

<template>
  <p v-if="!loaded" class="muted">{{ t('Chargement…') }}</p>
  <form v-else class="form sso-form" @submit.prevent="save">
    <p class="muted small">{{ t("Un bouton « GIF » dans la zone de saisie permet de chercher un GIF animé et de l'envoyer d'un clic. La recherche et les images viennent directement du fournisseur choisi : il voit donc l'adresse IP des personnes qui cherchent ou affichent un GIF (ses conditions interdisent de passer par le serveur Causerie). Tenor, de Google, a fermé en 2026.") }}</p>
    <label>{{ t('Fournisseur') }}
      <select v-model="form.provider">
        <option value="">{{ t('Aucun (GIF désactivés)') }}</option>
        <option value="klipy">Klipy</option>
        <option value="giphy">Giphy</option>
      </select>
    </label>
    <template v-if="form.provider">
      <i18n-t v-if="form.provider === 'klipy'" keypath="Créez une clé sur {lien} (« API Keys »). La clé d'essai est limitée à 100 recherches par heure pour tout le serveur ; demandez l'accès « Production » au même endroit pour lever la limite." tag="p" class="muted small" scope="global">
        <template #lien><a href="https://partner.klipy.com" target="_blank" rel="noopener noreferrer">partner.klipy.com</a></template>
      </i18n-t>
      <i18n-t v-else keypath="Créez une clé « API » sur {lien}. La clé d'essai est limitée à 100 recherches par heure pour tout le serveur ; la clé de production se demande à Giphy, qui peut la facturer." tag="p" class="muted small" scope="global">
        <template #lien><a href="https://developers.giphy.com/dashboard/" target="_blank" rel="noopener noreferrer">developers.giphy.com</a></template>
      </i18n-t>
      <label>{{ t('Clé') }}<input v-model="form.apiKey" autocomplete="off" spellcheck="false" required /></label>
      <label>{{ t('Filtre de contenu') }}
        <select v-model="form.filter">
          <option value="strict">{{ t('Strict (tout public)') }}</option>
          <option value="moyen">{{ t('Moyen') }}</option>
          <option value="aucun">{{ t('Aucun') }}</option>
        </select>
      </label>
    </template>
    <div class="form-actions"><button class="btn primary">{{ t('Enregistrer') }}</button></div>
  </form>
</template>
