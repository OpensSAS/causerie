<script setup>
/** Groupes d'utilisateurs : membres (à la main ou d'après le SSO) et canaux ou équipes rejoints d'office. */
import { computed, onMounted, reactive, ref } from 'vue';
import { api } from '../api.js';
import { state, attempt, toast } from '../store.js';
import Icon from '../components/Icon.vue';

const groups = ref([]);
const claim = ref('groups');
const savedClaim = ref('groups');
const rooms = ref([]);
const open = ref(null); // groupe déplié
const edit = reactive({ name: '', description: '', ssoName: '', roomIds: [] });
const members = ref([]);
const addUser = ref('');
const creating = ref(false);
const newName = ref('');
const roomFilter = ref('');
// Canaux montrés : ceux déjà choisis, puis ceux qui correspondent à la recherche.
const shownRooms = computed(() => {
  const q = roomFilter.value.trim().toLowerCase();
  const chosen = rooms.value.filter((r) => edit.roomIds.includes(r.id));
  const found = q ? rooms.value.filter((r) => !edit.roomIds.includes(r.id) && r.name.toLowerCase().includes(q)).slice(0, 30) : [];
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
  Object.assign(edit, { name: g.name, description: g.description, ssoName: g.ssoName ?? '', roomIds: g.rooms.map((r) => r.id) });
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
  if (ok) toast('Groupe créé', 'info');
}

async function save(g) {
  const ok = await attempt(async () => {
    const { group } = await api.patch(`/admin/groups/${g.id}`, { ...edit });
    replace(group);
    return true;
  });
  if (ok) toast('Groupe enregistré', 'info');
}

async function removeGroup(g) {
  if (!confirm(`Supprimer le groupe « ${g.name} » ? Ses membres quitteront les canaux qu'il leur ouvrait.`)) return;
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
  if (ok) toast('Réglage enregistré', 'info');
}

const candidates = computed(() => {
  const inGroup = new Set(members.value.map((m) => m.id));
  return Object.values(state.users)
    .filter((u) => !inGroup.has(u.id) && !u.bot)
    .sort((a, b) => a.displayName.localeCompare(b.displayName, 'fr'));
});
const toggleRoom = (id) => {
  const i = edit.roomIds.indexOf(id);
  if (i >= 0) edit.roomIds.splice(i, 1);
  else edit.roomIds.push(id);
};
</script>

<template>
  <section class="settings-card form">
    <p class="muted small">Un groupe réunit des personnes. Lié à des canaux ou à des équipes, il y fait entrer ses membres
      d'office, et les en fait sortir quand ils quittent le groupe. Avec le SSO, l'appartenance suit les groupes du fournisseur
      d'identité, mise à jour à chaque connexion.</p>
    <div class="form-actions start">
      <button v-if="!creating" class="btn primary" @click="creating = true"><Icon name="plus" :size="16" /> Nouveau groupe</button>
      <form v-else class="inline-form" @submit.prevent="create">
        <input v-model="newName" maxlength="60" placeholder="Nom du groupe (ex. Comptabilité)" aria-label="Nom du groupe" autofocus />
        <button class="btn primary" :disabled="!newName.trim()">Créer</button>
        <button type="button" class="btn" @click="creating = false">Annuler</button>
      </form>
    </div>
  </section>

  <p v-if="!groups.length" class="muted">Aucun groupe pour l'instant.</p>

  <section v-for="g in groups" :key="g.id" class="settings-card group-card" :class="{ open: open === g.id }">
    <button class="group-head" :aria-expanded="open === g.id" @click="openGroup(g)">
      <Icon name="users" />
      <span class="group-title">
        <strong>{{ g.name }}</strong>
        <small>{{ g.memberCount }} membre{{ g.memberCount > 1 ? 's' : '' }}<template v-if="g.ssoName"> · SSO « {{ g.ssoName }} »</template>
          <template v-if="g.rooms.length"> · {{ g.rooms.map((r) => r.name).join(', ') }}</template></small>
      </span>
      <Icon :name="open === g.id ? 'chevronUp' : 'chevronDown'" :size="16" />
    </button>

    <div v-if="open === g.id" class="group-body">
      <form class="form" @submit.prevent="save(g)">
        <div class="field-row">
          <label>Nom<input v-model="edit.name" maxlength="60" required /></label>
          <label>Groupe SSO correspondant
            <input v-model="edit.ssoName" maxlength="190" placeholder="ex. compta, ou l'identifiant du groupe Entra" spellcheck="false" />
          </label>
        </div>
        <label>Description<input v-model="edit.description" maxlength="250" /></label>
        <fieldset>
          <legend>Canaux et équipes rejoints d'office</legend>
          <input v-model="roomFilter" class="room-search" placeholder="Chercher un canal ou une équipe à ajouter…" aria-label="Chercher un canal" />
          <p v-if="!shownRooms.length" class="muted small">Aucun canal choisi.</p>
          <div class="room-picks">
            <label v-for="r in shownRooms" :key="r.id" class="check">
              <input type="checkbox" :checked="edit.roomIds.includes(r.id)" @change="toggleRoom(r.id)" />
              <Icon :name="r.isTeam ? 'team' : r.type === 'private' ? 'lock' : 'hash'" :size="14" /> {{ r.name }}
              <small v-if="r.teamName" class="muted">({{ r.teamName }})</small>
            </label>
          </div>
          <p class="muted small">Une équipe cochée fait aussi rejoindre ses canaux « automatiques ».</p>
        </fieldset>
        <div class="form-actions">
          <button type="button" class="btn danger" @click="removeGroup(g)">Supprimer le groupe</button>
          <button class="btn primary">Enregistrer</button>
        </div>
      </form>

      <h4>Membres</h4>
      <form class="inline-form" @submit.prevent="addMember(g)">
        <select v-model="addUser" aria-label="Personne à ajouter">
          <option value="" disabled>Ajouter une personne…</option>
          <option v-for="u in candidates" :key="u.id" :value="u.id">{{ u.displayName }} (@{{ u.username }})</option>
        </select>
        <button class="btn" :disabled="!addUser">Ajouter</button>
      </form>
      <ul class="group-members">
        <li v-for="m in members" :key="m.id">
          <span>{{ m.displayName }} <small class="muted">@{{ m.username }}</small></span>
          <span v-if="m.source === 'sso'" class="room-badge" title="D'après le fournisseur d'identité, à la dernière connexion">SSO</span>
          <button class="icon-btn small" :title="m.source === 'sso' ? 'Retirer (il reviendra à sa prochaine connexion si le SSO le place dans ce groupe)' : 'Retirer'"
            @click="removeMember(g, m)"><Icon name="x" :size="14" /></button>
        </li>
        <li v-if="!members.length" class="muted small">Personne dans ce groupe.</li>
      </ul>
    </div>
  </section>

  <form class="settings-card form" @submit.prevent="saveClaim">
    <h4>Synchronisation avec le SSO</h4>
    <label>Revendication qui porte les groupes dans le jeton
      <input v-model.trim="claim" maxlength="100" spellcheck="false" placeholder="groups" />
    </label>
    <p class="muted small">« groups » pour Keycloak, Authentik ou Microsoft Entra (qui envoie les identifiants des groupes ; activez
      « groups » dans la configuration du jeton). Si le jeton ne contient pas cette revendication, les groupes restent inchangés.</p>
    <div class="form-actions"><button class="btn primary" :disabled="claim === savedClaim || !claim">Enregistrer</button></div>
  </form>
</template>
