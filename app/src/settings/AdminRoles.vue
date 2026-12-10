<script setup>
/** Rôles et grille des permissions : une colonne par rôle, une ligne par permission. */
import { computed, onMounted, ref } from 'vue';
import { api } from '../api.js';
import { attempt, toast } from '../store.js';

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
    toast("Rôle créé avec les droits d'un utilisateur : ajustez ses cases.", 'info');
  }
}
async function rename(role) {
  const label = prompt('Nouveau nom du rôle', role.label);
  if (label && label !== role.label) await attempt(async () => (data.value = await api.patch(`/admin/roles/${role.name}`, { label })));
}
async function remove(role) {
  const n = role.userCount;
  if (!confirm(`Supprimer le rôle « ${role.label} » ?${n ? ` Ses ${n} compte(s) redeviendront « Utilisateur ».` : ''}`)) return;
  await attempt(async () => (data.value = await api.del(`/admin/roles/${role.name}`)));
}
</script>

<template>
  <p v-if="!data" class="muted">Chargement…</p>
  <template v-else>
    <p class="muted small">Chaque compte a un rôle ; il se change dans « Comptes ». Les administrateurs ont tous les droits.
      Pour les invités, les cases grisées restent interdites : un invité ne voit que les canaux où on l’a ajouté.</p>
    <div class="roles-grid-wrap">
      <table class="roles-grid">
        <thead>
          <tr>
            <th />
            <th v-for="r in data.roles" :key="r.name">
              <span class="role-head">{{ r.label }}</span>
              <small class="muted">{{ r.userCount }} compte{{ r.userCount > 1 ? 's' : '' }}</small>
              <span v-if="!r.builtin" class="role-tools">
                <button class="link" @click="rename(r)">Renommer</button> · <button class="link danger" @click="remove(r)">Supprimer</button>
              </span>
            </th>
          </tr>
        </thead>
        <tbody>
          <template v-for="(perms, group) in groups" :key="group">
            <tr class="group-row"><th :colspan="data.roles.length + 1">{{ group }}</th></tr>
            <tr v-for="p in perms" :key="p.key">
              <th scope="row">{{ p.label }}</th>
              <td v-for="r in data.roles" :key="r.name">
                <input type="checkbox" :aria-label="`${p.label} : ${r.label}`"
                  :checked="r.locked || (has(r, p.key) && !(r.name === 'guest' && !p.guestAllowed))"
                  :disabled="forced(r, p)" @change="toggle(r, p.key)" />
              </td>
            </tr>
          </template>
        </tbody>
      </table>
    </div>
    <form class="inline-form" @submit.prevent="create">
      <input v-model="newLabel" maxlength="60" placeholder="Nouveau rôle, ex. Prestataire" aria-label="Nom du nouveau rôle" />
      <button class="btn primary" :disabled="!newLabel.trim()">Créer le rôle</button>
    </form>
  </template>
</template>
