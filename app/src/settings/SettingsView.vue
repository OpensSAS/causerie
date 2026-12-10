<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, watch } from 'vue';
import { state } from '../store.js';
import Icon from '../components/Icon.vue';
import AccountSettings from './AccountSettings.vue';
import AdminUsers from './AdminUsers.vue';
import AdminInvites from './AdminInvites.vue';
import AdminWebhooks from './AdminWebhooks.vue';
import AdminBots from './AdminBots.vue';
import AdminSso from './AdminSso.vue';
import AdminMail from './AdminMail.vue';
import AdminBackup from './AdminBackup.vue';
import AdminBranding from './AdminBranding.vue';
import AdminGroups from './AdminGroups.vue';
import AdminRoles from './AdminRoles.vue';
import AdminAudit from './AdminAudit.vue';
import AdminEmojis from './AdminEmojis.vue';
import AdminRetention from './AdminRetention.vue';
import AdminCalls from './AdminCalls.vue';

/** Page de réglages plein écran : menu des sections à gauche, contenu à droite. */
const props = defineProps({ section: String });
const emit = defineEmits(['section', 'close']);

const ACCOUNT = [
  { id: 'profil', label: 'Profil', icon: 'user', hint: 'Photo, nom, statut et adresse email.' },
  { id: 'affichage', label: 'Affichage', icon: 'monitor', hint: 'Thème, taille du texte, accusés de lecture.' },
  { id: 'notifications', label: 'Notifications', icon: 'bell', hint: 'Alertes sur cet appareil et rattrapage par email.' },
  { id: 'securite', label: 'Sécurité', icon: 'lock', hint: 'Mot de passe et double authentification.' },
  { id: 'assistants', label: 'Assistants IA', icon: 'bot', hint: 'Relier un assistant compatible MCP à votre compte.' },
];
const ADMIN = [
  { id: 'comptes', label: 'Comptes', icon: 'users', hint: 'Créer, désactiver, changer le rôle des comptes.', component: AdminUsers },
  { id: 'roles', label: 'Rôles et permissions', icon: 'shield', hint: 'Ce que chaque rôle a le droit de faire.', component: AdminRoles },
  { id: 'groupes', label: 'Groupes', icon: 'team', hint: "Groupes de personnes, synchronisés avec le SSO, et les canaux qu'ils ouvrent.", component: AdminGroups },
  { id: 'invitations', label: 'Invitations', icon: 'link', hint: 'Liens d\'inscription et invitations par email.', component: AdminInvites },
  { id: 'webhooks', label: 'Webhooks', icon: 'code', hint: 'Faire écrire d\'autres outils dans un canal.', component: AdminWebhooks },
  { id: 'bots', label: 'Bots et commandes', icon: 'bot', hint: 'Comptes de bot et commandes « / ».', component: AdminBots },
  { id: 'visio', label: 'Appels et visio', icon: 'video', hint: 'Serveur Jitsi pour les appels audio et vidéo.', component: AdminCalls },
  { id: 'emoji', label: 'Emoji', icon: 'smile', hint: 'Emoji personnalisés, utilisables avec :nom:.', component: AdminEmojis },
  { id: 'sso', label: 'SSO', icon: 'key', hint: 'Connexion par un fournisseur d\'identité.', component: AdminSso },
  { id: 'emails', label: 'Emails', icon: 'mail', hint: 'Envoi des invitations, réinitialisations et rattrapages.', component: AdminMail },
  { id: 'retention', label: 'Conservation', icon: 'clock', hint: 'Suppression automatique des anciens messages.', component: AdminRetention },
  { id: 'audit', label: "Journal d'audit", icon: 'listOrdered', hint: "Qui a fait quoi en administration et sur la sécurité des comptes.", component: AdminAudit },
  { id: 'sauvegarde', label: 'Sauvegarde', icon: 'download', hint: 'Sauvegarde, restauration, export et import Rocket.Chat.', component: AdminBackup },
];
const BRANDING = [
  { id: 'identite', label: 'Nom et logo', icon: 'star', hint: "Nom de l'instance, logo et icône d'onglet." },
  { id: 'couleurs', label: 'Couleurs', icon: 'palette', hint: "Couleurs de l'interface, pour tout le monde." },
  { id: 'police', label: 'Police', icon: 'edit', hint: "Police de caractères de l'interface." },
  { id: 'connexion', label: 'Page de connexion', icon: 'lock', hint: "Ce que l'on voit avant de se connecter." },
  { id: 'accueil', label: "Écran d'accueil", icon: 'home', hint: "Ce que l'on voit quand aucune conversation n'est ouverte." },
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
    <nav class="settings-nav" aria-label="Sections des réglages">
      <button class="settings-back" @click="emit('close')"><Icon name="arrowLeft" /> Retour aux conversations</button>
      <div class="section-head"><span>Mon compte</span></div>
      <button v-for="s in ACCOUNT" :key="s.id" class="room-item" :class="{ active: current.id === s.id }"
        :aria-current="current.id === s.id ? 'page' : null" @click="emit('section', s.id)">
        <Icon :name="s.icon" /> <span class="room-name">{{ s.label }}</span>
      </button>
      <template v-if="isAdmin">
        <div class="section-head"><span>Administration</span></div>
        <button v-for="s in ADMIN" :key="s.id" class="room-item" :class="{ active: current.id === s.id }"
          :aria-current="current.id === s.id ? 'page' : null" @click="emit('section', s.id)">
          <Icon :name="s.icon" /> <span class="room-name">{{ s.label }}</span>
        </button>
        <div class="section-head"><span>Personnalisation</span></div>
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
