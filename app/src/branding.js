/**
 * Personnalisation de l'instance (réglée par l'administrateur) : nom, couleurs, police, logo, icône d'onglet.
 * Lue avant la connexion (page de connexion) puis tenue à jour en direct (événement « branding.updated »).
 */
import { reactive } from 'vue';
import { api, absolute } from './api.js';
import { t } from './i18n.js';

export const DEFAULT_COLORS = { brand: '#1f7a8c', accent: '#f2a541', sidebarBg: '#1d2b36', sidebarText: '#c9d4dc' };

export const FONTS = [
  { id: 'system', label: t('Système'), stack: "system-ui, -apple-system, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif" },
  { id: 'humanist', label: t('Humaniste'), stack: "'Segoe UI', 'Gill Sans', 'Trebuchet MS', Candara, Optima, sans-serif" },
  { id: 'geometric', label: t('Géométrique'), stack: "Avenir, 'Century Gothic', Montserrat, Futura, 'Trebuchet MS', sans-serif" },
  { id: 'rounded', label: t('Arrondie'), stack: "ui-rounded, 'SF Pro Rounded', 'Arial Rounded MT Bold', Nunito, Quicksand, sans-serif" },
  { id: 'serif', label: t('Avec empattements'), stack: "Charter, 'Bitstream Charter', Cambria, Georgia, 'Times New Roman', serif" },
];

export const branding = reactive({ siteName: 'Causerie', colors: { ...DEFAULT_COLORS }, font: 'system', login: {}, loaded: false });

export async function loadBranding() {
  try {
    applyBranding(await api.get('/branding'));
  } catch {
    /* serveur injoignable ou ancien : présentation par défaut */
  }
}

/** Couleurs dérivées : nuances claires, foncées et bordures calculées par le navigateur (color-mix). */
function colorVars(c) {
  const v = {};
  if (c.brand !== DEFAULT_COLORS.brand) {
    Object.assign(v, {
      '--brand': c.brand,
      '--brand-strong': `color-mix(in srgb, ${c.brand} 80%, var(--fg))`,
      '--brand-soft': `color-mix(in srgb, ${c.brand} 14%, var(--bg))`,
      '--brand-line': `color-mix(in srgb, ${c.brand} 45%, var(--bg))`,
    });
  }
  if (c.accent !== DEFAULT_COLORS.accent) {
    Object.assign(v, { '--accent': c.accent, '--accent-strong': `color-mix(in srgb, ${c.accent} 80%, black)` });
  }
  if (c.sidebarBg !== DEFAULT_COLORS.sidebarBg) {
    Object.assign(v, { '--side-bg': c.sidebarBg, '--side-bg-2': `color-mix(in srgb, ${c.sidebarBg} 86%, white)` });
  }
  if (c.sidebarText !== DEFAULT_COLORS.sidebarText) {
    Object.assign(v, { '--side-fg': c.sidebarText, '--side-fg-dim': `color-mix(in srgb, ${c.sidebarText} 62%, ${c.sidebarBg})` });
  }
  return v;
}

let applied = [];
let fontFace = null;

export function applyBranding(b) {
  Object.assign(branding, b, { colors: { ...DEFAULT_COLORS, ...(b.colors ?? {}) }, loaded: true });
  const root = document.documentElement;
  for (const name of applied) root.style.removeProperty(name);
  const vars = colorVars(branding.colors);

  // Police : une police de la liste, ou le fichier envoyé par l'administrateur.
  if (fontFace) {
    document.fonts.delete(fontFace);
    fontFace = null;
  }
  if (b.font === 'custom' && b.fontUrl) {
    fontFace = new FontFace('CauseriePerso', `url(${absolute(b.fontUrl)})`, { display: 'swap' });
    document.fonts.add(fontFace);
    fontFace.load().catch(() => {});
    vars['--font'] = `CauseriePerso, ${FONTS[0].stack}`;
  } else if (b.font && b.font !== 'system') {
    const f = FONTS.find((x) => x.id === b.font);
    if (f) vars['--font'] = f.stack;
  }
  for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
  applied = Object.keys(vars);

  // Icône d'onglet.
  const link = document.querySelector('link[rel="icon"]');
  if (link) {
    link.href = b.faviconUrl ? absolute(b.faviconUrl) : './favicon.svg';
    link.type = b.faviconUrl ? '' : 'image/svg+xml';
  }
}

/** Logo de l'instance, sinon celui de Causerie. */
export const logoUrl = () => (branding.logoUrl ? absolute(branding.logoUrl) : '/favicon.svg');
