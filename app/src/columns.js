// Largeur des colonnes (menu à gauche, panneau à droite), réglable à la souris et gardée sur cet appareil.
import { reactive } from 'vue';

const KEY = 'causerie.columns';
export const COLUMN_LIMITS = {
  left: { min: 200, max: 480, base: 260 },
  right: { min: 300, max: 800, base: 380 },
};
const MAIN_MIN = 360; // la conversation garde toujours cette largeur

function saved() {
  try {
    return JSON.parse(localStorage.getItem(KEY) || '{}') ?? {};
  } catch {
    return {};
  }
}
const clamp = (side, value) => {
  const { min, max, base } = COLUMN_LIMITS[side];
  const n = Number(value);
  return Number.isFinite(n) ? Math.round(Math.min(max, Math.max(min, n))) : base;
};
const start = saved();
export const columns = reactive({ left: clamp('left', start.left), right: clamp('right', start.right) });

/** Change une largeur ; `null` rétablit la largeur d'origine. `persist` à false pendant qu'on tire la poignée. */
export function setColumn(side, value, persist = true) {
  const other = side === 'left' ? columns.right : columns.left;
  // Ne pas écraser la conversation : la colonne s'arrête avant, quelle que soit la fenêtre.
  const room = Math.max(COLUMN_LIMITS[side].min, window.innerWidth - other - MAIN_MIN);
  columns[side] = Math.min(clamp(side, value ?? COLUMN_LIMITS[side].base), room);
  if (!persist) return;
  try {
    localStorage.setItem(KEY, JSON.stringify({ left: columns.left, right: columns.right }));
  } catch {
    // Stockage indisponible (navigation privée) : la largeur vaut pour cette visite.
  }
}
