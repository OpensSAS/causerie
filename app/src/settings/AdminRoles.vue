<script setup>
/** Rôles et grille des permissions : une colonne par rôle, une ligne par permission. */
import { computed, onMounted, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';
import { t, ts } from '../i18n.js';

const data = ref(null);
const newLabel = ref('');
const load = () => attempt(async () => (data.value = await api.get('/admin/roles')));
onMounted(load);

const groups = computed(() => {
  const out = {};
  for (const p of data.value?.permissions ?? []) (out[p.group] ??= []).push(p);
  return out;
});
const has = (role, key) => role.permissions.includes(key);
// Limites des invités imposées quoi qu'il arrive : case grisée.
const forced = (role, p) => role.locked || (role.name === 'guest' && !p.guestAllowed);

async function toggle(role, key) {
  const permissions = has(role, key) ? role.permissions.filter((k) => k !== key) : [...role.permissions, key];
  await attempt(async () => (data.value = await api.patch(`/admin/roles/${role.name}`, { permissions })));
}
async function create() {
  if (!newLabel.value.trim()) return;
  const ok = await attempt(async () => (data.value = await api.post('/admin/roles', { label: newLabel.value })));
  if (ok) {
    newLabel.value = '';
    toast(t("Rôle créé avec les droits d'un utilisateur : ajustez ses cases."), 'info');
  }
}
async function rename(role) {
  const label = prompt(t('Nouveau nom du rôle'), role.label);
  if (label && label !== role.label) await attempt(async () => (data.value = await api.patch(`/admin/roles/${role.name}`, { label })));
}
async function remove(role) {
  const n = role.userCount;
  const question = n
    ? t('Supprimer le rôle « {nom} » ? Son compte redeviendra « Utilisateur ». | Supprimer le rôle « {nom} » ? Ses {n} comptes redeviendront « Utilisateur ».', { nom: role.label, n }, n)
    : t('Supprimer le rôle « {nom} » ?', { nom: role.label });
  if (!confirm(question)) return;
  await attempt(async () => (data.value = await api.del(`/admin/roles/${role.name}`)));
}
</script>

<template>
  <p v-if="!data" class="muted">{{ t('Chargement…') }}</p>
  <template v-else>
    <p class="muted small">{{ t('Chaque compte a un rôle ; il se change dans « Comptes ». Les administrateurs ont tous les droits. Pour les invités, les cases grisées restent interdites : un invité ne voit que les canaux où on l’a ajouté.') }}</p>
    <div class="roles-grid-wrap">
      <table class="roles-grid">
        <thead>
          <tr>
            <th />
            <th v-for="r in data.roles" :key="r.name">
              <span class="role-head">{{ ts(r.label) }}</span>
              <small class="muted">{{ t('{n} compte | {n} comptes', r.userCount) }}</small>
              <span v-if="!r.builtin" class="role-tools">
                <button class="link" @click="rename(r)">{{ t('Renommer') }}</button> · <button class="link danger" @click="remove(r)">{{ t('Supprimer') }}</button>
              </span>
            </th>
          </tr>
        </thead>
        <tbody>
          <template v-for="(perms, group) in groups" :key="group">
            <tr class="group-row"><th :colspan="data.roles.length + 1">{{ ts(group) }}</th></tr>
            <tr v-for="p in perms" :key="p.key">
              <th scope="row">{{ ts(p.label) }}</th>
              <td v-for="r in data.roles" :key="r.name">
                <input type="checkbox" :aria-label="t('{nom} : {valeur}', { nom: ts(p.label), valeur: ts(r.label) })"
                  :checked="r.locked || (has(r, p.key) && !(r.name === 'guest' && !p.guestAllowed))"
                  :disabled="forced(r, p)" @change="toggle(r, p.key)" />
              </td>
            </tr>
          </template>
        </tbody>
      </table>
    </div>
    <form class="inline-form" @submit.prevent="create">
      <input v-model="newLabel" maxlength="60" :placeholder="t('Nouveau rôle, ex. Prestataire')" :aria-label="t('Nom du nouveau rôle')" />
      <button class="btn primary" :disabled="!newLabel.trim()">{{ t('Créer le rôle') }}</button>
    </form>
  </template>
</template>
