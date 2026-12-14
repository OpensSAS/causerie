<script setup>
/** Équipes : membres (à la main ou d'après le SSO), identifiant de mention, canaux rejoints d'office ou proposés. */
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import { t } from '../i18n.js';
import Icon from '../components/Icon.vue';

const groups = ref([]);
const claim = ref('groups');
const savedClaim = ref('groups');
const rooms = ref([]);
const open = ref(null); // groupe déplié
const edit = reactive({ name: '', handle: '', description: '', ssoName: '', rooms: [] }); // rooms : { id, autoJoin }
const members = ref([]);
const addUser = ref('');
const creating = ref(false);
const newName = ref('');
const roomFilter = ref('');
// Canaux montrés : ceux déjà choisis, puis ceux qui correspondent à la recherche.
const shownRooms = computed(() => {
  const q = roomFilter.value.trim().toLowerCase();
  const chosen = rooms.value.filter((r) => link(r.id));
  const found = q ? rooms.value.filter((r) => !link(r.id) && r.name.toLowerCase().includes(q)).slice(0, 30) : [];
  return [...chosen, ...found];
});

async function load() {
  await attempt(async () => {
    const r = await api.get('/admin/groups');
    groups.value = r.groups;
    claim.value = savedClaim.value = r.ssoClaim;
  });
}
onMounted(() => {
  load();
  api.get('/admin/rooms').then((r) => (rooms.value = r.rooms)).catch((e) => toast(e.message));
});

async function openGroup(g) {
  if (open.value === g.id) return (open.value = null);
  open.value = g.id;
  Object.assign(edit, { name: g.name, handle: g.handle ?? '', description: g.description, ssoName: g.ssoName ?? '',
    rooms: g.rooms.map((r) => ({ id: r.id, autoJoin: r.autoJoin })) });
  members.value = [];
  await attempt(async () => (members.value = (await api.get(`/admin/groups/${g.id}/members`)).members));
}

function replace(g) {
  groups.value = groups.value.map((x) => (x.id === g.id ? g : x));
}

async function create() {
  const ok = await attempt(async () => {
    const { group } = await api.post('/admin/groups', { name: newName.value });
    groups.value = [...groups.value, group].sort((a, b) => a.name.localeCompare(b.name, 'fr'));
    newName.value = '';
    creating.value = false;
    openGroup(group);
    return true;
  });
  if (ok) toast(t('Équipe créée'), 'info');
}

async function save(g) {
  const ok = await attempt(async () => {
    const { group } = await api.patch(`/admin/groups/${g.id}`, { ...edit });
    replace(group);
    edit.handle = group.handle ?? '';
    return true;
  });
  if (ok) toast(t('Équipe enregistrée'), 'info');
}

async function removeGroup(g) {
  if (!confirm(t("Supprimer l'équipe « {nom} » ? Ses membres quitteront les canaux où elle seule les faisait entrer.", { nom: g.name }))) return;
  await attempt(async () => {
    await api.del(`/admin/groups/${g.id}`);
    groups.value = groups.value.filter((x) => x.id !== g.id);
    open.value = null;
  });
}

async function addMember(g) {
  if (!addUser.value) return;
  await attempt(async () => {
    const { group } = await api.post(`/admin/groups/${g.id}/members`, { userIds: [Number(addUser.value)] });
    replace(group);
    members.value = (await api.get(`/admin/groups/${g.id}/members`)).members;
    addUser.value = '';
  });
}

async function removeMember(g, m) {
  await attempt(async () => {
    const { group } = await api.del(`/admin/groups/${g.id}/members/${m.id}`);
    replace(group);
    members.value = members.value.filter((x) => x.id !== m.id);
  });
}

async function saveClaim() {
  const ok = await attempt(async () => {
    await api.put('/admin/groups-settings', { ssoClaim: claim.value });
    savedClaim.value = claim.value;
    return true;
  });
  if (ok) toast(t('Réglage enregistré'), 'info');
}

const candidates = computed(() => {
  const inGroup = new Set(members.value.map((m) => m.id));
  return Object.values(state.users)
    .filter((u) => !inGroup.has(u.id) && !u.bot)
    .sort((a, b) => a.displayName.localeCompare(b.displayName, 'fr'));
});
function link(id) {
  return edit.rooms.find((r) => r.id === id);
}
const toggleRoom = (id) => {
  const i = edit.rooms.findIndex((r) => r.id === id);
  if (i >= 0) edit.rooms.splice(i, 1);
  else edit.rooms.push({ id, autoJoin: true });
};
</script>

<template>
  <section class="settings-card form">
    <p class="muted small">{{ t("Une équipe réunit des personnes. On l'invite dans un canal : ses membres y entrent, puis y entrent et en sortent avec elle. On la mentionne avec son identifiant ({'@'}compta) pour prévenir ses membres présents dans le canal. Avec le SSO, l'appartenance suit les groupes du fournisseur d'identité, mise à jour à chaque connexion.") }}</p>
    <div class="form-actions start">
      <button v-if="!creating" class="btn primary" @click="creating = true"><Icon name="plus" :size="16" /> {{ t('Nouvelle équipe') }}</button>
      <form v-else class="inline-form" @submit.prevent="create">
        <input v-model="newName" maxlength="60" :placeholder="t('Nom de l\'équipe (ex. Comptabilité)')" :aria-label="t('Nom de l\'équipe')" autofocus />
        <button class="btn primary" :disabled="!newName.trim()">{{ t('Créer') }}</button>
        <button type="button" class="btn" @click="creating = false">{{ t('Annuler') }}</button>
      </form>
    </div>
  </section>

  <p v-if="!groups.length" class="muted">{{ t("Aucune équipe pour l'instant.") }}</p>

  <section v-for="g in groups" :key="g.id" class="settings-card group-card" :class="{ open: open === g.id }">
    <button class="group-head" :aria-expanded="open === g.id" @click="openGroup(g)">
      <Icon name="team" />
      <span class="group-title">
        <strong>{{ g.name }}</strong>
        <small>@{{ g.handle }} · {{ t('{n} membre | {n} membres', g.memberCount) }}<template v-if="g.ssoName"> · {{ t('SSO « {nom} »', { nom: g.ssoName }) }}</template>
          <template v-if="g.rooms.length"> · {{ g.rooms.map((r) => r.name).join(', ') }}</template></small>
      </span>
      <Icon :name="open === g.id ? 'chevronUp' : 'chevronDown'" :size="16" />
    </button>

    <div v-if="open === g.id" class="group-body">
      <form class="form" @submit.prevent="save(g)">
        <div class="field-row">
          <label>{{ t('Nom') }}<input v-model="edit.name" maxlength="60" required /></label>
          <label>{{ t('Identifiant de mention') }}
            <input v-model.trim="edit.handle" maxlength="32" required pattern="[a-z0-9][a-z0-9._\-]+" spellcheck="false" autocapitalize="off"
              :title="t('2 à 32 caractères : lettres minuscules sans accent, chiffres, point, tiret')" />
            <small class="muted">{{ t("On écrit {'@'}{id} pour prévenir l'équipe.", { id: edit.handle || t('identifiant') }) }}</small>
          </label>
        </div>
        <div class="field-row">
          <label>{{ t('Groupe SSO correspondant') }}
            <input v-model="edit.ssoName" maxlength="190" :placeholder="t('ex. compta, ou l\'identifiant du groupe Entra')" spellcheck="false" />
          </label>
          <label>{{ t('Description') }}<input v-model="edit.description" maxlength="250" /></label>
        </div>
        <fieldset>
          <legend>{{ t("Canaux de l'équipe") }}</legend>
          <input v-model="roomFilter" class="room-search" :placeholder="t('Chercher un canal à ajouter…')" :aria-label="t('Chercher un canal')" />
          <p v-if="!shownRooms.length" class="muted small">{{ t('Aucun canal choisi.') }}</p>
          <div class="room-picks">
            <div v-for="r in shownRooms" :key="r.id" class="check" :class="{ picked: link(r.id) }">
              <label class="check">
                <input type="checkbox" :checked="!!link(r.id)" @change="toggleRoom(r.id)" />
                <Icon :name="r.type === 'private' ? 'lock' : 'hash'" :size="14" /> {{ r.name }}
              </label>
              <label v-if="link(r.id)" class="room-auto">
                <input v-model="link(r.id).autoJoin" type="checkbox" /> {{ t("rejoint d'office") }}
              </label>
            </div>
          </div>
          <p class="muted small">{{ t("« Rejoint d'office » : les membres de l'équipe entrent dans le canal et en sortent avec elle. Sans cela, le canal leur est seulement proposé dans l'annuaire.") }}</p>
        </fieldset>
        <div class="form-actions">
          <button type="button" class="btn danger" @click="removeGroup(g)">{{ t("Supprimer l'équipe") }}</button>
          <button class="btn primary">{{ t('Enregistrer') }}</button>
        </div>
      </form>

      <h4>{{ t('Membres') }}</h4>
      <form class="inline-form" @submit.prevent="addMember(g)">
        <select v-model="addUser" :aria-label="t('Personne à ajouter')">
          <option value="" disabled>{{ t('Ajouter une personne…') }}</option>
          <option v-for="u in candidates" :key="u.id" :value="u.id">{{ u.displayName }} (@{{ u.username }})</option>
        </select>
        <button class="btn" :disabled="!addUser">{{ t('Ajouter') }}</button>
      </form>
      <ul class="group-members">
        <li v-for="m in members" :key="m.id">
          <span>{{ m.displayName }} <small class="muted">@{{ m.username }}</small></span>
          <span v-if="m.source === 'sso'" class="room-badge" :title="t('D\'après le fournisseur d\'identité, à la dernière connexion')">SSO</span>
          <button class="icon-btn small" :title="m.source === 'sso' ? t('Retirer (il reviendra à sa prochaine connexion si le SSO le place dans cette équipe)') : t('Retirer')"
            @click="removeMember(g, m)"><Icon name="x" :size="14" /></button>
        </li>
        <li v-if="!members.length" class="muted small">{{ t('Personne dans cette équipe.') }}</li>
      </ul>
    </div>
  </section>

  <form class="settings-card form" @submit.prevent="saveClaim">
    <h4>{{ t('Synchronisation avec le SSO') }}</h4>
    <label>{{ t('Revendication qui porte les groupes dans le jeton') }}
      <input v-model.trim="claim" maxlength="100" spellcheck="false" placeholder="groups" />
    </label>
    <p class="muted small">{{ t('« groups » pour Keycloak, Authentik ou Microsoft Entra (qui envoie les identifiants des groupes ; activez « groups » dans la configuration du jeton). Si le jeton ne contient pas cette revendication, les équipes restent inchangées.') }}</p>
    <div class="form-actions"><button class="btn primary" :disabled="claim === savedClaim || !claim">{{ t('Enregistrer') }}</button></div>
  </form>
</template>
