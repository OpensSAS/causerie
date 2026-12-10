/** Emoji personnalisés connus (nom → adresse de l'image), remplis par le magasin. */
import { reactive } from 'vue';
import { absolute } from './api.js';

export const customEmoji = reactive({});

export function setCustomEmojis(list) {
  for (const k of Object.keys(customEmoji)) delete customEmoji[k];
  for (const e of list) customEmoji[e.name] = absolute(e.url);
}

/** « :nom: » d'un emoji personnalisé connu → son nom ; sinon null. */
export function customName(text) {
  const m = /^:([a-z0-9_-]{2,40}):$/.exec(text ?? '');
  return m && customEmoji[m[1]] ? m[1] : null;
}
