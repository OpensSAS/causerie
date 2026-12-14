<script setup>
import { onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t, ts } from '../i18n.js';
import Avatar from '../components/Avatar.vue';

const users = ref(null);
const blank = () => ({ username: '', displayName: '', email: '', password: '', role: 'user', guestDays: 30 });
const DAY = 86_400_000;
// Durées proposées pour un compte invité ; 0 : sans fin.
const GUEST_DAYS = [[7, t('Valable 7 jours')], [30, t('Valable 30 jours')], [90, t('Valable 3 mois')], [365, t('Valable 1 an')], [0, t('Sans fin')]];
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
const roles = ref([{ name: 'user', label: t('Utilisateur') }, { name: 'guest', label: t('Invité') }, { name: 'admin', label: t('Administrateur') }]);
onMounted(() => {
  load();
  api.get('/roles').then((r) => (roles.value = r.roles)).catch(() => {});
});
async function reset2fa(u) {
  if (!confirm(t('Désactiver la double authentification de {nom} ? (téléphone perdu, par exemple)', { nom: u.displayName }))) return;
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
    toast(t('Compte créé'), 'info');
  }
}

function resetPassword(u) {
  const p = prompt(t('Nouveau mot de passe pour {nom} (8 caractères minimum) :', { nom: u.username }));
  if (p) patch(u.id, { password: p });
}
</script>

<template>
  <form class="form inline-form" @submit.prevent="create">
    <h4>{{ t('Créer un compte') }}</h4>
    <input v-model="form.username" :placeholder="t('Identifiant')" required />
    <input v-model="form.displayName" :placeholder="t('Nom affiché')" />
    <input v-model="form.email" type="email" :placeholder="t('Email (facultatif, pour le SSO)')" />
    <input v-model="form.password" :placeholder="t('Mot de passe (8+)')" type="password" autocomplete="new-password" minlength="8" required />
    <select v-model="form.role" :aria-label="t('Rôle')">
      <option v-for="r in roles" :key="r.name" :value="r.name">{{ ts(r.label) }}</option>
    </select>
    <select v-if="form.role === 'guest'" v-model.number="form.guestDays" :title="t('Durée du compte invité')">
      <option v-for="d in GUEST_DAYS" :key="d[0]" :value="d[0]">{{ d[1] }}</option>
    </select>
    <button class="btn primary">{{ t('Créer') }}</button>
  </form>

  <div class="table-scroll">
    <table class="admin-table">
      <thead><tr><th>{{ t('Compte') }}</th><th>{{ t('Email') }}</th><th>{{ t('Rôle') }}</th><th>{{ t('Créé le') }}</th><th>{{ t('État') }}</th><th /></tr></thead>
      <tbody>
        <tr v-for="u in (users ?? []).filter((x) => !x.bot)" :key="u.id" :class="{ disabled: u.disabled }">
          <td>
            <div class="user-cell">
              <Avatar :user="u" :size="28" :online="!!u.online" />
              <span><strong>{{ u.displayName }}</strong><small>@{{ u.username }}</small></span>
            </div>
          </td>
          <td>
            <input class="email-cell" type="email" :value="u.email ?? ''" placeholder="—" :title="t('Sert à relier le compte à la connexion SSO')"
              @change="patch(u.id, { email: $event.target.value })" />
          </td>
          <td>
            <select :value="u.role" :disabled="u.id === state.me.id"
              @change="patch(u.id, $event.target.value === 'guest' ? { role: 'guest', expiresAt: Date.now() + 30 * DAY } : { role: $event.target.value })">
              <option v-for="r in roles" :key="r.name" :value="r.name">{{ ts(r.label) }}</option>
            </select>
            <label v-if="u.role === 'guest'" class="expiry" :class="{ expired: expired(u) }" :title="t('Fin du compte invité (vide : sans fin)')">
              <span>{{ expired(u) ? t('A expiré le') : t('Jusqu’au') }}</span>
              <input type="date" :value="toDate(u.expiresAt)" :min="toDate(Date.now() + DAY)" @change="setExpiry(u, $event.target.value)" />
              <span v-if="!u.expiresAt" class="muted">{{ t('sans fin') }}</span>
            </label>
          </td>
          <td class="nowrap">{{ formatDateTime(u.createdAt) }}</td>
          <td class="nowrap">{{ u.disabled ? t('Désactivé') : expired(u) ? t('Expiré') : u.online ? t('En ligne') : t('Actif') }}
            <span v-if="u.twoFactor" class="tfa-badge" :title="t('Double authentification active')">2FA</span></td>
          <td class="row-actions">
            <button class="btn small" @click="resetPassword(u)">{{ t('Mot de passe') }}</button>
            <button v-if="u.twoFactor" class="btn small" :title="t('Désactiver la double authentification')" @click="reset2fa(u)">{{ t('Retirer la 2FA') }}</button>
            <button v-if="u.id !== state.me.id" class="btn small" :class="{ danger: !u.disabled }" @click="patch(u.id, { disabled: !u.disabled })">
              {{ u.disabled ? t('Réactiver') : t('Désactiver') }}
            </button>
          </td>
        </tr>
      </tbody>
    </table>
  </div>
</template>
