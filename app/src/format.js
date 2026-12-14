import { t, dateLocale } from './i18n.js';

export function formatTime(ts) {
  return new Date(ts).toLocaleTimeString(dateLocale(), { hour: '2-digit', minute: '2-digit' });
}

/** Heure aujourd'hui, « Hier », sinon la date courte (liste des conversations). */
/** Icône d'un salon : équipe, privé, public, conversation. */
export const roomIcon = (r) => (r.type === 'dm' ? 'users' : r.parentId ? 'discussion' : r.type === 'private' ? 'lock' : 'hash');

export function formatShort(ts) {
  const d = new Date(ts);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) return formatTime(ts);
  if (d.toDateString() === new Date(Date.now() - 86400_000).toDateString()) return t('Hier');
  return d.toLocaleDateString(dateLocale(), { day: 'numeric', month: 'short', year: d.getFullYear() === now.getFullYear() ? undefined : '2-digit' });
}

export function formatDay(ts) {
  const d = new Date(ts);
  const today = new Date();
  const yesterday = new Date(Date.now() - 86400_000);
  if (d.toDateString() === today.toDateString()) return t("Aujourd'hui");
  if (d.toDateString() === yesterday.toDateString()) return t('Hier');
  return d.toLocaleDateString(dateLocale(), {
    weekday: 'long', day: 'numeric', month: 'long',
    year: d.getFullYear() === today.getFullYear() ? undefined : 'numeric',
  });
}

export function formatDateTime(ts) {
  return new Date(ts).toLocaleString(dateLocale(), { dateStyle: 'medium', timeStyle: 'short' });
}

export function formatSize(bytes) {
  if (bytes < 1024) return t('{n} o', { n: bytes });
  if (bytes < 1024 * 1024) return t('{n} Ko', { n: (bytes / 1024).toFixed(0) });
  return t('{n} Mo', { n: (bytes / 1024 / 1024).toFixed(1) });
}

export const QUICK_EMOJIS = ['👍', '❤️', '😂', '🎉', '😮', '😢', '🙏', '👀', '✅', '🔥', '👏', '🚀', '🤔', '💯', '😅', '👌'];

/* Couleur propre à chaque personne : celle de son avatar, et la même teinte pour son nom dans les messages. */
export const AVATAR_COLORS = ['#e07a5f', '#3d85c6', '#81b29a', '#9b5de5', '#f2a541', '#00a6a6', '#c05299', '#6a994e', '#d1495b', '#577590'];
export const avatarColor = (id) => AVATAR_COLORS[(id ?? 0) % AVATAR_COLORS.length];

const hexRgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const lum = (rgb) => {
  const [r, g, b] = rgb.map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a, b) => {
  const [x, y] = [lum(a), lum(b)].sort((m, n) => n - m);
  return (x + 0.05) / (y + 0.05);
};
const toHex = (rgb) => `#${rgb.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`;
/** Teinte de la couleur, foncée (thème clair) ou éclaircie (thème sombre) juste assez pour un contraste de 4,5:1. */
function readable(hex, bg, towards) {
  const base = hexRgb(hex);
  const target = hexRgb(bg);
  for (let t = 0; t <= 1; t += 0.05) {
    const rgb = base.map((v, i) => v + (towards[i] - v) * t);
    if (contrast(rgb, target) >= 4.5) return toHex(rgb);
  }
  return toHex(towards);
}
const authorCache = new Map();
/** Variables CSS de la couleur d'un nom d'auteur (thème clair et sombre). */
export function authorStyle(id) {
  if (!authorCache.has(id)) {
    const c = avatarColor(id);
    authorCache.set(id, { '--author': readable(c, '#ffffff', [0, 0, 0]), '--author-dark': readable(c, '#1b232b', [255, 255, 255]) });
  }
  return authorCache.get(id);
}
