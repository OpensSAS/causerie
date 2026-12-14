import { createApp } from 'vue';
import App from './App.vue';
import { isApp } from './api.js';
import { state, attempt, linkedMessageId, openMessageById, applyPrefs } from './store.js';
import { i18n } from './i18n.js';

// Thème et taille du texte dès le chargement (avant même la connexion).
applyPrefs();
import './styles.css';

// Dans l'application, les liens externes et les fichiers joints s'ouvrent
// avec le navigateur ou le programme du système, pas dans la fenêtre Causerie.
// Un lien vers un message de ce serveur s'ouvre dans Causerie, au bon endroit.
document.addEventListener('click', (e) => {
  const a = e.target.closest?.('a[href]');
  const id = a && linkedMessageId(a.href);
  if (!id || !state.me) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  attempt(() => openMessageById(id));
}, true);

if (isApp) {
  document.addEventListener('click', async (e) => {
    const a = e.target.closest?.('a[href]');
    if (!a || a.target !== '_blank') return;
    e.preventDefault();
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    openUrl(a.href).catch((err) => console.error('Ouverture impossible', err));
  });
}

createApp(App).use(i18n).mount('#app');
