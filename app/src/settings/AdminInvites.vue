<script setup>
import { computed, onMounted, reactive, ref } from 'vue';
import { isApp, serverUrl } from '../api.js';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';

const invites = ref(null);
const blank = () => ({ note: '', emailDomains: '', roomIds: [], maxUses: '', expiresInDays: '7', emails: '', guest: false, guestDays: '30' });
const mailEnabled = computed(() => !!state.me.mailEnabled);
const form = reactive(blank());

const channels = computed(() =>
  Object.values(state.rooms).filter((r) => r.type !== 'dm').sort((a, b) => a.name.localeCompare(b.name)),
);

const load = () => attempt(async () => (invites.value = (await api.get('/admin/invites')).invites));
onMounted(load);

const link = (i) => `${isApp ? serverUrl() : location.origin}${i.path}`;

async function create() {
  const ok = await attempt(async () => {
    const r = await api.post('/admin/invites', {
      note: form.note,
      emailDomains: form.emailDomains,
      roomIds: form.roomIds.map(Number),
      maxUses: form.maxUses ? Number(form.maxUses) : null,
      expiresInDays: form.expiresInDays ? Number(form.expiresInDays) : null,
      emails: form.emails,
      guest: form.guest,
      guestDays: form.guest && form.guestDays ? Number(form.guestDays) : null,
    });
    if (r.invite) await navigator.clipboard.writeText(link(r.invite)).catch(() => {});
    return r;
  });
  if (ok) {
    Object.assign(form, blank());
    toast(ok.sent ? `${ok.sent} invitation${ok.sent > 1 ? 's' : ''} envoyée${ok.sent > 1 ? 's' : ''} par email` : 'Invitation créée, lien copié', 'info');
    load();
  }
}

async function copy(i) {
  await navigator.clipboard.writeText(link(i));
  toast('Lien copié', 'info');
}

async function revoke(i, revoked) {
  await attempt(() => api.patch(`/admin/invites/${i.id}`, { revoked }));
  load();
}

async function remove(i) {
  if (!confirm('Supprimer cette invitation ? Les comptes déjà créés restent.')) return;
  await attempt(() => api.del(`/admin/invites/${i.id}`));
  load();
}
</script>

<template>
  <form class="form inline-form" @submit.prevent="create">
    <h4>Nouveau lien d'invitation</h4>
    <input v-model="form.note" placeholder="Note (ex. Équipe compta)" maxlength="120" />
    <input v-model="form.emailDomains" placeholder="Domaines email autorisés (ex. opens.fr) — vide : tous" />
    <select v-model="form.expiresInDays" aria-label="Validité">
      <option value="1">Valable 1 jour</option>
      <option value="7">Valable 7 jours</option>
      <option value="30">Valable 30 jours</option>
      <option value="">Sans date limite</option>
    </select>
    <textarea v-if="mailEnabled" v-model="form.emails" rows="2"
      placeholder="Envoyer par email à… (adresses séparées par des virgules) — vide : un lien à partager" />
    <input v-if="!form.emails.trim()" v-model="form.maxUses" type="number" min="1" max="10000" placeholder="Nombre d'inscriptions max (vide : illimité)" />
    <select v-model="form.roomIds" multiple size="4" aria-label="Canaux rejoints" title="Canaux rejoints à l'inscription (Ctrl+clic pour plusieurs)">
      <option v-for="r in channels" :key="r.id" :value="r.id">#{{ r.name }}</option>
    </select>
    <label class="check guest-check"><input v-model="form.guest" type="checkbox" /> Comptes invités
      <small class="muted">ne voient que les canaux choisis</small></label>
    <select v-if="form.guest" v-model="form.guestDays" aria-label="Durée des comptes invités">
      <option value="7">Comptes valables 7 jours</option>
      <option value="30">Comptes valables 30 jours</option>
      <option value="90">Comptes valables 3 mois</option>
      <option value="365">Comptes valables 1 an</option>
      <option value="">Comptes sans fin</option>
    </select>
    <button class="btn primary">Créer le lien</button>
  </form>
  <p class="muted small">
    La personne qui ouvre le lien choisit son identifiant et son mot de passe ; elle rejoint #general et les canaux
    choisis (un invité : les canaux choisis seulement). Envoyée par email, l'invitation est personnelle (une seule inscription) et l'adresse est confirmée d'office.
    <template v-if="!mailEnabled"><strong>Attention</strong> : l'envoi d'emails n'est pas réglé (onglet Emails). Un lien
    partagé ne prouve pas que l'adresse saisie appartient à la personne ; le filtre par domaine évite les erreurs mais
    n'est pas une protection.</template>
    <template v-else>Avec un lien partagé, l'adresse saisie reçoit un lien de confirmation.</template>
  </p>

  <p v-if="invites && !invites.length" class="muted">Aucune invitation pour l'instant.</p>
  <ul v-else class="hook-list">
    <li v-for="i in invites ?? []" :key="i.id" :class="{ disabled: i.problem }">
      <div class="hook-head">
        <strong>{{ i.email || i.note || 'Invitation' }}</strong>
        <span class="muted small">créée le {{ formatDateTime(i.createdAt) }}</span>
        <span v-if="i.guest" class="guest-badge">invités{{ i.guestDays ? ` · ${i.guestDays} j` : '' }}</span>
        <span v-if="i.problem" class="room-badge">{{ i.problem }}</span>
      </div>
      <div class="hook-line">
        <code class="hook-secret">{{ link(i) }}</code>
        <button class="btn small" :disabled="!!i.problem" @click="copy(i)">Copier</button>
      </div>
      <div class="hook-line muted small">
        {{ i.uses }} inscription{{ i.uses > 1 ? 's' : '' }}{{ i.maxUses ? ` sur ${i.maxUses}` : '' }}
        · {{ i.expiresAt ? `expire le ${formatDateTime(i.expiresAt)}` : 'sans date limite' }}
        · {{ i.emailDomains.length ? i.emailDomains.map((d) => '@' + d).join(', ') : 'toute adresse' }}
        <template v-if="i.rooms.length"> · rejoint {{ i.rooms.map((r) => '#' + r.name).join(', ') }}</template>
      </div>
      <div class="hook-line">
        <span class="row-actions">
          <button class="btn small" @click="revoke(i, !i.revoked)">{{ i.revoked ? 'Rétablir' : 'Retirer le lien' }}</button>
          <button class="btn small danger" @click="remove(i)">Supprimer</button>
        </span>
      </div>
    </li>
  </ul>
</template>
