// Langue de l'interface (bibliothèque vue-i18n).
//
// Le texte français sert de clé : `t('Enregistrer')`. Le français n'a donc pas de table ; les autres
// langues en ont une par domaine dans `locales/<langue>/*.json` (clé française -> traduction). Un texte
// sans traduction s'affiche en français.
//
// - Valeur variable : `t('Bonjour {nom}', { nom })`.
// - Pluriel : `t('{n} membre | {n} membres', n)` (singulier | pluriel).
// - Caractères spéciaux de vue-i18n : écrire `{'@'}` pour @, `{'|'}` pour |, `{'{'}` et `{'}'}` pour les accolades.
// - Phrase contenant une balise : `<i18n-t keypath="Fixée par {v}." tag="p" scope="global"><template #v><code>X</code></template></i18n-t>`.
//
// La langue est propre à l'appareil ; en changer recharge la page (les libellés définis au chargement
// des modules sont ainsi tous relus).
import { createI18n } from 'vue-i18n';

export const LANGS = [
  { id: 'fr', label: 'Français', date: 'fr-FR' },
  { id: 'en', label: 'English', date: 'en-GB' },
];

const KEY = 'causerie.lang';

function initial() {
  let saved = null;
  try {
    saved = localStorage.getItem(KEY);
  } catch { /* stockage indisponible */ }
  if (LANGS.some((l) => l.id === saved)) return saved;
  const nav = (navigator.language || 'fr').slice(0, 2).toLowerCase();
  return LANGS.some((l) => l.id === nav) ? nav : 'fr';
}

// Tables de traduction : tous les fichiers d'une langue sont fusionnés.
const files = import.meta.glob('./locales/*/*.json', { eager: true, import: 'default' });
const messages = { fr: {} };
for (const [path, table] of Object.entries(files)) {
  const lang = path.split('/')[2];
  messages[lang] = { ...(messages[lang] ?? {}), ...table };
}

export const i18n = createI18n({
  legacy: false,
  locale: initial(),
  fallbackLocale: 'fr',
  fallbackFormat: true,
  missingWarn: false,
  fallbackWarn: false,
  // En français, zéro s'accorde au singulier (« 0 message »), contrairement à l'anglais.
  pluralRules: { fr: (n, forms) => (forms === 2 ? (Math.abs(n) > 1 ? 1 : 0) : Math.min(Math.abs(n), forms - 1)) },
  messages,
});

/** Traduit un texte français (voir l'en-tête pour les variables et le pluriel). */
export const t = i18n.global.t;

// Textes venus du serveur (erreurs, noms de rôles et de permissions…) : table à part, cherchée telle
// quelle, car ces textes ne suivent pas la syntaxe des messages vue-i18n. Sans traduction : le texte reçu.
const serverFiles = import.meta.glob('./locales-server/*.json', { eager: true, import: 'default' });
const serverTexts = Object.fromEntries(Object.entries(serverFiles).map(([path, table]) => [path.split('/')[2].replace('.json', ''), table]));

/** Traduit un texte reçu du serveur, s'il est connu. */
export const ts = (text) => (typeof text === 'string' && serverTexts[lang()]?.[text]) || text;

export const lang = () => i18n.global.locale.value;

/** Code de langue pour les dates et les nombres (`toLocaleString(dateLocale(), …)`). */
export const dateLocale = () => LANGS.find((l) => l.id === lang())?.date ?? 'fr-FR';

export function setLang(id) {
  if (id === lang() || !LANGS.some((l) => l.id === id)) return;
  localStorage.setItem(KEY, id);
  location.reload();
}

document.documentElement.lang = lang();
