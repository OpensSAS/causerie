<script setup>
/** Personnalisation de l'instance : identité, couleurs, police, page de connexion, écran d'accueil. */
import { computed, onMounted, reactive, ref } from 'vue';
import { api, absolute } from '../api.js';
import { attempt, toast } from '../store.js';
import { DEFAULT_COLORS, FONTS, applyBranding } from '../branding.js';
import { t } from '../i18n.js';
import Icon from '../components/Icon.vue';

/** Ce que l'écran montre : identité, couleurs, police, connexion ou accueil. */
defineProps({ part: String });

const b = ref(null);
const form = reactive({ siteName: '', colors: { ...DEFAULT_COLORS }, font: 'system', login: { title: '', text: '' }, home: { title: '', text: '', links: [], roomIds: [] } });
const publicRooms = ref([]);
const busy = ref('');

function fill(data) {
  b.value = data;
  form.siteName = data.siteName;
  form.colors = { ...DEFAULT_COLORS, ...data.colors };
  form.font = data.font;
  form.login = { title: data.login?.title ?? '', text: data.login?.text ?? '' };
  form.home = {
    title: data.home?.title ?? '', text: data.home?.text ?? '',
    links: (data.home?.links ?? []).map((l) => ({ ...l })), roomIds: [...(data.home?.roomIds ?? [])],
  };
}

onMounted(async () => {
  await attempt(async () => fill(await api.get('/admin/branding')));
  api.get('/rooms/browse').then((r) => (publicRooms.value = r.rooms.filter((x) => x.type === 'public' || !x.type))).catch(() => {});
});

async function save(fields, message) {
  const ok = await attempt(async () => {
    const data = await api.put('/admin/branding', fields);
    fill(data);
    applyBranding(data);
    return true;
  });
  if (ok) toast(message, 'info');
}

async function upload(slot, e) {
  const file = e.target.files?.[0];
  e.target.value = '';
  if (!file) return;
  busy.value = slot;
  const fd = new FormData();
  fd.append('file', file, file.name);
  await attempt(async () => {
    const data = await api.post(`/admin/branding/${slot}`, fd);
    fill(data);
    applyBranding(data);
  });
  busy.value = '';
}

async function removeFile(slot) {
  await attempt(async () => {
    const data = await api.del(`/admin/branding/${slot}`);
    fill(data);
    applyBranding(data);
  });
}

const COLOR_FIELDS = [
  ['brand', t('Couleur principale'), t('Boutons, liens, conversation ouverte.')],
  ['accent', t("Couleur d'accent"), t('Mentions et alertes.')],
  ['sidebarBg', t('Fond de la barre latérale'), ''],
  ['sidebarText', t('Texte de la barre latérale'), ''],
];
const colorsChanged = computed(() => b.value && COLOR_FIELDS.some(([k]) => form.colors[k] !== b.value.colors[k]));
const isDefaultColors = computed(() => COLOR_FIELDS.every(([k]) => form.colors[k] === DEFAULT_COLORS[k]));
const validHex = (v) => /^#[0-9a-f]{6}$/i.test(v);

const fontStack = (id) => FONTS.find((f) => f.id === id)?.stack;
const toggleRoom = (id) => {
  const i = form.home.roomIds.indexOf(id);
  if (i >= 0) form.home.roomIds.splice(i, 1);
  else form.home.roomIds.push(id);
};
</script>

<template>
  <template v-if="b">
    <!-- Identité -->
    <template v-if="part === 'identite'">
      <form class="settings-card form" @submit.prevent="save({ siteName: form.siteName }, t('Nom enregistré'))">
        <h4>{{ t("Nom de l'instance") }}</h4>
        <input v-model="form.siteName" maxlength="40" placeholder="Causerie" :aria-label="t('Nom de l\'instance')" />
        <p class="muted small">{{ t("Affiché dans l'onglet du navigateur, sur la page de connexion et sur l'écran d'accueil.") }}</p>
        <div class="form-actions"><button class="btn primary" :disabled="form.siteName === b.siteName">{{ t('Enregistrer') }}</button></div>
      </form>
      <section v-for="slot in [['logo', t('Logo'), t('PNG, SVG, WebP… 2 Mo au plus. Un logo horizontal ou carré, sur fond transparent de préférence.')], ['favicon', t('Icône d\'onglet'), t('Petite image carrée (32 × 32 px ou plus), PNG, SVG ou ICO, 512 Ko au plus.')]]"
        :key="slot[0]" class="settings-card form">
        <h4>{{ slot[1] }}</h4>
        <div class="brand-file">
          <div class="brand-preview" :class="slot[0]">
            <img v-if="b[`${slot[0]}Url`]" :src="absolute(b[`${slot[0]}Url`])" alt="" />
            <img v-else src="/favicon.svg" alt="" class="default" />
          </div>
          <div class="brand-file-actions">
            <label class="btn" :class="{ disabled: busy === slot[0] }">
              <Icon name="upload" :size="16" /> {{ busy === slot[0] ? t('Envoi…') : t('Choisir une image') }}
              <input type="file" accept="image/*,.ico" hidden @change="upload(slot[0], $event)" />
            </label>
            <button v-if="b[`${slot[0]}Url`]" class="btn" type="button" @click="removeFile(slot[0])">{{ t('Revenir à celui de Causerie') }}</button>
          </div>
        </div>
        <p class="muted small">{{ slot[2] }}</p>
      </section>
    </template>

    <!-- Couleurs -->
    <template v-else-if="part === 'couleurs'">
      <form class="settings-card form" @submit.prevent="save({ colors: form.colors }, t('Couleurs enregistrées'))">
        <div class="color-grid">
          <label v-for="c in COLOR_FIELDS" :key="c[0]" class="color-field">
            <span>{{ c[1] }}<small v-if="c[2]">{{ c[2] }}</small></span>
            <span class="color-input">
              <input v-model="form.colors[c[0]]" type="color" :aria-label="c[1]" />
              <input v-model.trim="form.colors[c[0]]" maxlength="7" :class="{ invalid: !validHex(form.colors[c[0]]) }" spellcheck="false" />
            </span>
          </label>
        </div>
        <div class="color-sample" :style="{ '--s-brand': form.colors.brand, '--s-accent': form.colors.accent, '--s-side': form.colors.sidebarBg, '--s-side-fg': form.colors.sidebarText }">
          <div class="sample-side">
            <span class="sample-item">#&nbsp;general</span>
            <span class="sample-item active">#&nbsp;{{ t('projets') }}</span>
            <span class="sample-item">#&nbsp;support <b>@2</b></span>
          </div>
          <div class="sample-main">
            <i18n-t keypath="{apercu} — un {lien} et une {mention}." tag="p" scope="global">
              <template #apercu><strong>{{ t('Aperçu') }}</strong></template>
              <template #lien><a>{{ t('lien') }}</a></template>
              <template #mention><mark>@mention</mark></template>
            </i18n-t>
            <span class="sample-btn">{{ t('Bouton') }}</span>
          </div>
        </div>
        <div class="form-actions">
          <button type="button" class="btn" :disabled="isDefaultColors" @click="form.colors = { ...DEFAULT_COLORS }">{{ t("Couleurs d'origine") }}</button>
          <button class="btn primary" :disabled="!colorsChanged || !COLOR_FIELDS.every(([k]) => validHex(form.colors[k]))">{{ t('Enregistrer') }}</button>
        </div>
        <p class="muted small">{{ t("Le thème sombre garde ses fonds sombres ; il reprend la couleur principale et la couleur d'accent.") }}</p>
      </form>
    </template>

    <!-- Police -->
    <template v-else-if="part === 'police'">
      <section class="settings-card form">
        <div class="font-list" role="radiogroup" :aria-label="t('Police')">
          <button v-for="f in FONTS" :key="f.id" type="button" role="radio" :aria-checked="form.font === f.id" class="font-choice"
            :class="{ active: form.font === f.id }" :style="{ fontFamily: f.stack }" @click="form.font = f.id; save({ font: f.id }, t('Police enregistrée'))">
            <span class="radio" :class="{ on: form.font === f.id }" />
            <span><strong>{{ f.label }}</strong><small>{{ t('Portez ce vieux whisky au juge blond qui fume.') }}</small></span>
          </button>
          <button v-if="b.fontUrl" type="button" role="radio" :aria-checked="form.font === 'custom'" class="font-choice" :class="{ active: form.font === 'custom' }"
            style="font-family: CauseriePerso, system-ui" @click="form.font = 'custom'; save({ font: 'custom' }, t('Police enregistrée'))">
            <span class="radio" :class="{ on: form.font === 'custom' }" />
            <span><strong>{{ b.fontName || t('Police personnalisée') }}</strong><small>{{ t('Portez ce vieux whisky au juge blond qui fume.') }}</small></span>
          </button>
        </div>
        <p class="muted small">{{ t("Les polices de la liste viennent de l'ordinateur de chacun : le rendu varie un peu d'un système à l'autre.") }}</p>
      </section>
      <section class="settings-card form">
        <h4>{{ t('Votre police') }}</h4>
        <p class="muted small">{{ t("Envoyez le fichier de la police de votre charte (WOFF2 de préférence, ou WOFF, TTF, OTF ; 3 Mo au plus). Vérifiez que sa licence permet de l'utiliser sur un site ou une application.") }}</p>
        <div class="brand-file-actions">
          <label class="btn" :class="{ disabled: busy === 'font' }">
            <Icon name="upload" :size="16" /> {{ busy === 'font' ? t('Envoi…') : b.fontUrl ? t('Remplacer le fichier') : t('Choisir un fichier') }}
            <input type="file" accept=".woff2,.woff,.ttf,.otf" hidden @change="upload('font', $event)" />
          </label>
          <button v-if="b.fontUrl" class="btn" type="button" @click="removeFile('font')">{{ t('Retirer') }}</button>
        </div>
      </section>
    </template>

    <!-- Page de connexion -->
    <template v-else-if="part === 'connexion'">
      <form class="settings-card form" @submit.prevent="save({ login: form.login }, t('Page de connexion enregistrée'))">
        <label>{{ t('Titre') }}<input v-model="form.login.title" maxlength="80" :placeholder="b.siteName" /></label>
        <label>{{ t("Texte d'accueil") }}
          <textarea v-model="form.login.text" rows="4" maxlength="1000" :placeholder="t('Ex. Messagerie interne de l\'entreprise. En cas de souci : support{\'@\'}…')" />
        </label>
        <p class="muted small">{{ t('Mise en forme possible : **gras**, *italique*, [lien](https://…).') }}</p>
        <div class="form-actions"><button class="btn primary">{{ t('Enregistrer') }}</button></div>
      </form>
      <section class="settings-card form">
        <h4>{{ t('Image de fond') }}</h4>
        <div class="brand-file">
          <div class="brand-preview background">
            <img v-if="b.backgroundUrl" :src="absolute(b.backgroundUrl)" alt="" />
            <span v-else class="muted small">{{ t('Couleur de la barre latérale') }}</span>
          </div>
          <div class="brand-file-actions">
            <label class="btn" :class="{ disabled: busy === 'background' }">
              <Icon name="upload" :size="16" /> {{ busy === 'background' ? t('Envoi…') : t('Choisir une image') }}
              <input type="file" accept="image/*" hidden @change="upload('background', $event)" />
            </label>
            <button v-if="b.backgroundUrl" class="btn" type="button" @click="removeFile('background')">{{ t('Retirer') }}</button>
          </div>
        </div>
        <p class="muted small">{{ t('Grande image (1920 px de large environ), JPEG ou WebP, 5 Mo au plus.') }}</p>
      </section>
    </template>

    <!-- Écran d'accueil -->
    <template v-else-if="part === 'accueil'">
      <form class="settings-card form" @submit.prevent="save({ home: form.home }, t('Écran d\'accueil enregistré'))">
        <label>{{ t('Titre') }}<input v-model="form.home.title" maxlength="80" :placeholder="t('Bienvenue sur {nom}', { nom: b.siteName })" /></label>
        <label>{{ t('Texte') }}
          <textarea v-model="form.home.text" rows="6" maxlength="4000" :placeholder="t('Présentez l\'outil, les règles de la maison, qui contacter…')" />
        </label>
        <p class="muted small">{{ t('Mise en forme Markdown : **gras**, listes, [liens](https://…), titres.') }}</p>

        <h4>{{ t('Liens utiles') }}</h4>
        <div v-for="(l, i) in form.home.links" :key="i" class="link-row">
          <input v-model="l.label" :placeholder="t('Libellé (ex. Intranet)')" maxlength="60" :aria-label="t('Libellé')" />
          <input v-model="l.url" placeholder="https://…" maxlength="500" :aria-label="t('Adresse')" />
          <button type="button" class="icon-btn" :title="t('Retirer ce lien')" @click="form.home.links.splice(i, 1)"><Icon name="x" :size="16" /></button>
        </div>
        <div><button v-if="form.home.links.length < 12" type="button" class="btn small" @click="form.home.links.push({ label: '', url: '' })">
          <Icon name="plus" :size="14" /> {{ t('Ajouter un lien') }}</button></div>

        <h4>{{ t('Canaux conseillés') }}</h4>
        <p class="muted small">{{ t('Proposés aux nouveaux venus, avec un bouton pour les rejoindre (canaux publics seulement).') }}</p>
        <div class="room-picks">
          <label v-for="r in publicRooms" :key="r.id" class="check">
            <input type="checkbox" :checked="form.home.roomIds.includes(r.id)" @change="toggleRoom(r.id)" /> #{{ r.name }}
          </label>
          <p v-if="!publicRooms.length" class="muted small">{{ t('Aucun canal public.') }}</p>
        </div>
        <div class="form-actions"><button class="btn primary">{{ t('Enregistrer') }}</button></div>
      </form>
    </template>
  </template>
</template>
