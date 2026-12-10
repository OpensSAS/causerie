// Fonctions propres à l'application (Tauri). Dans le navigateur, elles se replient sur
// les API web ou ne font rien. Les modules Tauri ne sont chargés que dans l'application.
import { isApp } from './api.js';

/** Permission d'afficher des notifications : 'granted' | 'denied' | 'default' | 'unsupported'. */
export async function notificationPermission() {
  if (isApp) {
    const n = await import('@tauri-apps/plugin-notification');
    return (await n.isPermissionGranted()) ? 'granted' : 'default';
  }
  return typeof Notification === 'undefined' ? 'unsupported' : Notification.permission;
}

export async function requestNotificationPermission() {
  if (isApp) {
    const n = await import('@tauri-apps/plugin-notification');
    return n.requestPermission();
  }
  return Notification.requestPermission();
}

/** Affiche une notification système. `onClick` n'est appelé que dans le navigateur. */
export async function showNotification({ title, body, tag, onClick }) {
  if (isApp) {
    const n = await import('@tauri-apps/plugin-notification');
    if (await n.isPermissionGranted()) n.sendNotification({ title, body });
    return;
  }
  if (typeof Notification === 'undefined' || Notification.permission !== 'granted') return;
  const notif = new Notification(title, { body, tag, icon: '/favicon.svg' });
  notif.onclick = () => {
    window.focus();
    onClick?.();
    notif.close();
  };
}

let lastBadge = -1;
/** Pastille de non-lus sur l'icône de l'application (barre des tâches, zone de notification). */
export async function setUnreadBadge(count) {
  if (!isApp || count === lastBadge) return;
  lastBadge = count;
  const { invoke } = await import('@tauri-apps/api/core');
  invoke('set_unread', { count }).catch(() => {});
}

/** Lancement au démarrage du système : null si non disponible (navigateur, mobile). */
export async function autostartEnabled() {
  if (!isApp) return null;
  try {
    const a = await import('@tauri-apps/plugin-autostart');
    return await a.isEnabled();
  } catch {
    return null;
  }
}

export async function setAutostart(on) {
  const a = await import('@tauri-apps/plugin-autostart');
  if (on) await a.enable();
  else await a.disable();
}

/** Ouvre une adresse dans le navigateur du système (application) ou l'onglet courant (web). */
export async function openExternal(url) {
  if (!isApp) {
    location.href = url;
    return;
  }
  const { openUrl } = await import('@tauri-apps/plugin-opener');
  await openUrl(url);
}
