<script setup>
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import Avatar from '../components/Avatar.vue';

const users = ref(null);
const blank = () => ({ username: '', displayName: '', email: '', password: '', role: 'user', guestDays: 30 });
const DAY = 86_400_000;
// Durées proposées pour un compte invité ; 0 : sans fin.
const GUEST_DAYS = [[7, '7 jours'], [30, '30 jours'], [90, '3 mois'], [365, '1 an'], [0, 'Sans fin']];
/** Fin de validité → valeur d'un champ date (AAAA-MM-JJ, heure locale). */
const toDate = (ms) => (ms ? new Date(ms - new Date(ms).getTimezoneOffset() * 60000).toISOString().slice(0, 10) : '');
const expired = (u) => u.expiresAt && u.expiresAt <= Date.now();
function setExpiry(u, value) {
  if (!value) return patch(u.id, { noExpiry: true });
  const end = new Date(`${value}T23:59:59`).getTime();
  patch(u.id, { expiresAt: end });
}
const form = reactive(blank());

const load = () => api.get('/admin/users').then((r) => (users.value = r.users)).catch((e) => toast(e.message));
// Rôles : Administrateur, Utilisateur, Invité et les rôles personnalisés.
const roles = ref([{ name: 'user', label: 'Utilisateur' }, { name: 'guest', label: 'Invité' }, { name: 'admin', label: 'Administrateur' }]);
onMounted(() => {
  load();
  api.get('/roles').then((r) => (roles.value = r.roles)).catch(() => {});
});
async function reset2fa(u) {
  if (!confirm(`Désactiver la double authentification de ${u.displayName} ? (téléphone perdu, par exemple)`)) return;
  await attempt(() => api.del(`/admin/users/${u.id}/2fa`));
  load();
}

async function patch(id, data) {
  await attempt(() => api.patch(`/admin/users/${id}`, data));
  load();
}

async function create() {
  const ok = await attempt(async () => {
    const { guestDays, ...data } = form;
    if (form.role === 'guest' && guestDays) data.expiresAt = Date.now() + guestDays * DAY;
    await api.post('/admin/users', data);
    return true;
  });
  if (ok) {
    Object.assign(form, blank());
    load();
    toast('Compte créé', 'info');
  }
}

function resetPassword(u) {
  const p = prompt(`Nouveau mot de passe pour ${u.username} (8 caractères minimum) :`);
  if (p) patch(u.id, { password: p });
}
</script>

<template>
  <form class="form inline-form" @submit.prevent="create">
    <h4>Créer un compte</h4>
    <input v-model="form.username" placeholder="Identifiant" required />
    <input v-model="form.displayName" placeholder="Nom affiché" />
    <input v-model="form.email" type="email" placeholder="Email (facultatif, pour le SSO)" />
    <input v-model="form.password" placeholder="Mot de passe (8+)" type="password" autocomplete="new-password" minlength="8" required />
    <select v-model="form.role" aria-label="Rôle">
      <option v-for="r in roles" :key="r.name" :value="r.name">{{ r.label }}</option>
    </select>
    <select v-if="form.role === 'guest'" v-model.number="form.guestDays" title="Durée du compte invité">
      <option v-for="d in GUEST_DAYS" :key="d[0]" :value="d[0]">{{ d[0] ? `Valable ${d[1]}` : d[1] }}</option>
    </select>
    <button class="btn primary">Créer</button>
  </form>

  <div class="table-scroll">
    <table class="admin-table">
      <thead><tr><th>Compte</th><th>Email</th><th>Rôle</th><th>Créé le</th><th>État</th><th /></tr></thead>
      <tbody>
        <tr v-for="u in (users ?? []).filter((x) => !x.bot)" :key="u.id" :class="{ disabled: u.disabled }">
          <td>
            <div class="user-cell">
              <Avatar :user="u" :size="28" :online="!!u.online" />
              <span><strong>{{ u.displayName }}</strong><small>@{{ u.username }}</small></span>
            </div>
          </td>
          <td>
            <input class="email-cell" type="email" :value="u.email ?? ''" placeholder="—" title="Sert à relier le compte à la connexion SSO"
              @change="patch(u.id, { email: $event.target.value })" />
          </td>
          <td>
            <select :value="u.role" :disabled="u.id === state.me.id"
              @change="patch(u.id, $event.target.value === 'guest' ? { role: 'guest', expiresAt: Date.now() + 30 * DAY } : { role: $event.target.value })">
              <option v-for="r in roles" :key="r.name" :value="r.name">{{ r.label }}</option>
            </select>
            <label v-if="u.role === 'guest'" class="expiry" :class="{ expired: expired(u) }" title="Fin du compte invité (vide : sans fin)">
              <span>{{ expired(u) ? "A expiré le" : "Jusqu’au" }}</span>
              <input type="date" :value="toDate(u.expiresAt)" :min="toDate(Date.now() + DAY)" @change="setExpiry(u, $event.target.value)" />
              <span v-if="!u.expiresAt" class="muted">sans fin</span>
            </label>
          </td>
          <td class="nowrap">{{ formatDateTime(u.createdAt) }}</td>
          <td class="nowrap">{{ u.disabled ? 'Désactivé' : expired(u) ? 'Expiré' : u.online ? 'En ligne' : 'Actif' }}
            <span v-if="u.twoFactor" class="tfa-badge" title="Double authentification active">2FA</span></td>
          <td class="row-actions">
            <button class="btn small" @click="resetPassword(u)">Mot de passe</button>
            <button v-if="u.twoFactor" class="btn small" title="Désactiver la double authentification" @click="reset2fa(u)">Retirer la 2FA</button>
            <button v-if="u.id !== state.me.id" class="btn small" :class="{ danger: !u.disabled }" @click="patch(u.id, { disabled: !u.disabled })">
              {{ u.disabled ? 'Réactiver' : 'Désactiver' }}
            </button>
          </td>
        </tr>
      </tbody>
    </table>
  </div>
</template>
