<script setup>
import { computed, onMounted, reactive, ref } from 'vue';
import { isApp, serverUrl } from '../api.js';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { formatDateTime } from '../format.js';
import { t } from '../i18n.js';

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
    toast(ok.sent ? t('{n} invitation envoyée par email | {n} invitations envoyées par email', ok.sent) : t('Invitation créée, lien copié'), 'info');
    load();
  }
}

async function copy(i) {
  await navigator.clipboard.writeText(link(i));
  toast(t('Lien copié'), 'info');
}

async function revoke(i, revoked) {
  await attempt(() => api.patch(`/admin/invites/${i.id}`, { revoked }));
  load();
}

async function remove(i) {
  if (!confirm(t('Supprimer cette invitation ? Les comptes déjà créés restent.'))) return;
  await attempt(() => api.del(`/admin/invites/${i.id}`));
  load();
}
</script>

<template>
  <form class="form inline-form" @submit.prevent="create">
    <h4>{{ t("Nouveau lien d'invitation") }}</h4>
    <input v-model="form.note" :placeholder="t('Note (ex. Équipe compta)')" maxlength="120" />
    <input v-model="form.emailDomains" :placeholder="t('Domaines email autorisés (ex. opens.fr) — vide : tous')" />
    <select v-model="form.expiresInDays" :aria-label="t('Validité')">
      <option value="1">{{ t('Valable 1 jour') }}</option>
      <option value="7">{{ t('Valable 7 jours') }}</option>
      <option value="30">{{ t('Valable 30 jours') }}</option>
      <option value="">{{ t('Sans date limite') }}</option>
    </select>
    <textarea v-if="mailEnabled" v-model="form.emails" rows="2"
      :placeholder="t('Envoyer par email à… (adresses séparées par des virgules) — vide : un lien à partager')" />
    <input v-if="!form.emails.trim()" v-model="form.maxUses" type="number" min="1" max="10000" :placeholder="t('Nombre d\'inscriptions max (vide : illimité)')" />
    <select v-model="form.roomIds" multiple size="4" :aria-label="t('Canaux rejoints')" :title="t('Canaux rejoints à l\'inscription (Ctrl+clic pour plusieurs)')">
      <option v-for="r in channels" :key="r.id" :value="r.id">#{{ r.name }}</option>
    </select>
    <label class="check guest-check"><input v-model="form.guest" type="checkbox" /> {{ t('Comptes invités') }}
      <small class="muted">{{ t('ne voient que les canaux choisis') }}</small></label>
    <select v-if="form.guest" v-model="form.guestDays" :aria-label="t('Durée des comptes invités')">
      <option value="7">{{ t('Comptes valables 7 jours') }}</option>
      <option value="30">{{ t('Comptes valables 30 jours') }}</option>
      <option value="90">{{ t('Comptes valables 3 mois') }}</option>
      <option value="365">{{ t('Comptes valables 1 an') }}</option>
      <option value="">{{ t('Comptes sans fin') }}</option>
    </select>
    <button class="btn primary">{{ t('Créer le lien') }}</button>
  </form>
  <p class="muted small">
    {{ t("La personne qui ouvre le lien choisit son identifiant et son mot de passe ; elle rejoint #general et les canaux choisis (un invité : les canaux choisis seulement). Envoyée par email, l'invitation est personnelle (une seule inscription) et l'adresse est confirmée d'office.") }}
    <i18n-t v-if="!mailEnabled" keypath="{attention} : l'envoi d'emails n'est pas réglé (onglet Emails). Un lien partagé ne prouve pas que l'adresse saisie appartient à la personne ; le filtre par domaine évite les erreurs mais n'est pas une protection." scope="global"><template #attention><strong>{{ t('Attention') }}</strong></template></i18n-t>
    <template v-else>{{ t("Avec un lien partagé, l'adresse saisie reçoit un lien de confirmation.") }}</template>
  </p>

  <p v-if="invites && !invites.length" class="muted">{{ t("Aucune invitation pour l'instant.") }}</p>
  <ul v-else class="hook-list">
    <li v-for="i in invites ?? []" :key="i.id" :class="{ disabled: i.problem }">
      <div class="hook-head">
        <strong>{{ i.email || i.note || t('Invitation') }}</strong>
        <span class="muted small">{{ t('créée le {date}', { date: formatDateTime(i.createdAt) }) }}</span>
        <span v-if="i.guest" class="guest-badge">{{ i.guestDays ? t('invités · {n} j', { n: i.guestDays }) : t('invités') }}</span>
        <span v-if="i.problem" class="room-badge">{{ i.problem }}</span>
      </div>
      <div class="hook-line">
        <code class="hook-secret">{{ link(i) }}</code>
        <button class="btn small" :disabled="!!i.problem" @click="copy(i)">{{ t('Copier') }}</button>
      </div>
      <div class="hook-line muted small">
        {{ i.maxUses ? t('{n} inscription sur {max} | {n} inscriptions sur {max}', { n: i.uses, max: i.maxUses }, i.uses) : t('{n} inscription | {n} inscriptions', i.uses) }}
        · {{ i.expiresAt ? t('expire le {date}', { date: formatDateTime(i.expiresAt) }) : t('sans date limite') }}
        · {{ i.emailDomains.length ? i.emailDomains.map((d) => '@' + d).join(', ') : t('toute adresse') }}
        <template v-if="i.rooms.length"> · {{ t('rejoint {canaux}', { canaux: i.rooms.map((r) => '#' + r.name).join(', ') }) }}</template>
      </div>
      <div class="hook-line">
        <span class="row-actions">
          <button class="btn small" @click="revoke(i, !i.revoked)">{{ i.revoked ? t('Rétablir') : t('Retirer le lien') }}</button>
          <button class="btn small danger" @click="remove(i)">{{ t('Supprimer') }}</button>
        </span>
      </div>
    </li>
  </ul>
</template>
