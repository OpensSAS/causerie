<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, watch } from 'vue';
import { state } from '../store.js';
import { t } from '../i18n.js';
import Icon from '../components/Icon.vue';
import AccountSettings from './AccountSettings.vue';
import AdminUsers from './AdminUsers.vue';
import AdminInvites from './AdminInvites.vue';
import AdminWebhooks from './AdminWebhooks.vue';
import AdminBots from './AdminBots.vue';
import AdminSso from './AdminSso.vue';
import AdminMail from './AdminMail.vue';
import AdminMailTemplates from './AdminMailTemplates.vue';
import AdminBackup from './AdminBackup.vue';
import AdminBranding from './AdminBranding.vue';
import AdminGroups from './AdminGroups.vue';
import AdminRoles from './AdminRoles.vue';
import AdminAudit from './AdminAudit.vue';
import AdminEmojis from './AdminEmojis.vue';
import AdminRetention from './AdminRetention.vue';
import AdminCalls from './AdminCalls.vue';
import AdminGifs from './AdminGifs.vue';

/** Page de réglages plein écran : menu des sections à gauche, contenu à droite. */
const props = defineProps({ section: String });
const emit = defineEmits(['section', 'close']);

const ACCOUNT = [
  { id: 'profil', label: t('Profil'), icon: 'user', hint: t('Photo, nom, statut et adresse email.') },
  { id: 'affichage', label: t('Affichage'), icon: 'monitor', hint: t('Thème, taille du texte, accusés de lecture.') },
  { id: 'notifications', label: t('Notifications'), icon: 'bell', hint: t('Alertes sur cet appareil et rattrapage par email.') },
  { id: 'securite', label: t('Sécurité'), icon: 'lock', hint: t('Mot de passe et double authentification.') },
  { id: 'assistants', label: t('Assistants IA'), icon: 'bot', hint: t('Relier un assistant compatible MCP à votre compte.') },
];
const ADMIN = [
  { id: 'comptes', label: t('Comptes'), icon: 'users', hint: t('Créer, désactiver, changer le rôle des comptes.'), component: AdminUsers },
  { id: 'roles', label: t('Rôles et permissions'), icon: 'shield', hint: t('Ce que chaque rôle a le droit de faire.'), component: AdminRoles },
  { id: 'groupes', label: t('Équipes'), icon: 'team', hint: t("Équipes : leurs membres (à la main ou d'après le SSO), leur mention et leurs canaux."), component: AdminGroups },
  { id: 'invitations', label: t('Invitations'), icon: 'link', hint: t('Liens d\'inscription et invitations par email.'), component: AdminInvites },
  { id: 'webhooks', label: t('Webhooks'), icon: 'code', hint: t('Faire écrire d\'autres outils dans un canal.'), component: AdminWebhooks },
  { id: 'bots', label: t('Bots et commandes'), icon: 'bot', hint: t('Comptes de bot et commandes « / ».'), component: AdminBots },
  { id: 'visio', label: t('Appels et visio'), icon: 'video', hint: t('Serveur Jitsi pour les appels audio et vidéo.'), component: AdminCalls },
  { id: 'gifs', label: t('GIF'), icon: 'smile', hint: t('GIF animés dans les messages, avec Giphy ou Klipy.'), component: AdminGifs },
  { id: 'emoji', label: t('Emoji'), icon: 'smile', hint: t('Emoji personnalisés, utilisables avec :nom:.'), component: AdminEmojis },
  { id: 'sso', label: t('SSO'), icon: 'key', hint: t('Connexion par un fournisseur d\'identité.'), component: AdminSso },
  { id: 'emails', label: t('Emails'), icon: 'mail', hint: t('Envoi des invitations, réinitialisations et rattrapages.'), component: AdminMail },
  { id: 'modeles', label: t("Modèles d'emails"), icon: 'edit', hint: t("Objet, HTML et texte de chaque email envoyé."), component: AdminMailTemplates },
  { id: 'retention', label: t('Conservation'), icon: 'clock', hint: t('Suppression automatique des anciens messages.'), component: AdminRetention },
  { id: 'audit', label: t("Journal d'audit"), icon: 'listOrdered', hint: t("Qui a fait quoi en administration et sur la sécurité des comptes."), component: AdminAudit },
  { id: 'sauvegarde', label: t('Sauvegarde'), icon: 'download', hint: t('Sauvegarde, restauration, export et import Rocket.Chat.'), component: AdminBackup },
];
const BRANDING = [
  { id: 'identite', label: t('Nom et logo'), icon: 'star', hint: t("Nom de l'instance, logo et icône d'onglet.") },
  { id: 'couleurs', label: t('Couleurs'), icon: 'palette', hint: t("Couleurs de l'interface, pour tout le monde.") },
  { id: 'police', label: t('Police'), icon: 'edit', hint: t("Police de caractères de l'interface.") },
  { id: 'connexion', label: t('Page de connexion'), icon: 'lock', hint: t("Ce que l'on voit avant de se connecter.") },
  { id: 'accueil', label: t("Écran d'accueil"), icon: 'home', hint: t("Ce que l'on voit quand aucune conversation n'est ouverte.") },
].map((s) => ({ ...s, component: AdminBranding, props: { part: s.id } }));

const isAdmin = computed(() => state.me.role === 'admin');
const current = computed(() => {
  const all = isAdmin.value ? [...ACCOUNT, ...ADMIN, ...BRANDING] : ACCOUNT;
  return all.find((s) => s.id === props.section) ?? ACCOUNT[0];
});

// Échap revient aux conversations, sauf si une fenêtre (confirmation…) est ouverte par-dessus.
const onKey = (e) => {
  if (e.key === 'Escape' && !document.querySelector('.modal-backdrop')) emit('close');
};
onMounted(() => window.addEventListener('keydown', onKey));

// Sur téléphone, le menu est une bande qui défile : on y garde la section courante visible.
watch(current, () => nextTick(() => document.querySelector('.settings-nav [aria-current]')?.scrollIntoView({ block: 'nearest', inline: 'center' })),
  { immediate: true });
onBeforeUnmount(() => window.removeEventListener('keydown', onKey));
</script>

<template>
  <div class="settings">
    <nav class="settings-nav" :aria-label="t('Sections des réglages')">
      <button class="settings-back" @click="emit('close')"><Icon name="arrowLeft" /> {{ t('Retour aux conversations') }}</button>
      <div class="section-head"><span>{{ t('Mon compte') }}</span></div>
      <button v-for="s in ACCOUNT" :key="s.id" class="room-item" :class="{ active: current.id === s.id }"
        :aria-current="current.id === s.id ? 'page' : null" @click="emit('section', s.id)">
        <Icon :name="s.icon" /> <span class="room-name">{{ s.label }}</span>
      </button>
      <template v-if="isAdmin">
        <div class="section-head"><span>{{ t('Administration') }}</span></div>
        <button v-for="s in ADMIN" :key="s.id" class="room-item" :class="{ active: current.id === s.id }"
          :aria-current="current.id === s.id ? 'page' : null" @click="emit('section', s.id)">
          <Icon :name="s.icon" /> <span class="room-name">{{ s.label }}</span>
        </button>
        <div class="section-head"><span>{{ t('Personnalisation') }}</span></div>
        <button v-for="s in BRANDING" :key="s.id" class="room-item" :class="{ active: current.id === s.id }"
          :aria-current="current.id === s.id ? 'page' : null" @click="emit('section', s.id)">
          <Icon :name="s.icon" /> <span class="room-name">{{ s.label }}</span>
        </button>
      </template>
    </nav>

    <main class="settings-main">
      <div class="settings-content" :class="{ wide: !!current.component }">
        <header class="settings-head">
          <h1>{{ current.label }}</h1>
          <p class="muted">{{ current.hint }}</p>
        </header>
        <component :is="current.component" v-if="current.component" :key="current.id" v-bind="current.props ?? {}" @close="emit('close')" />
        <AccountSettings v-else :section="current.id" />
      </div>
    </main>
  </div>
</template>
