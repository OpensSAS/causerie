/**
 * Small, safe Markdown subset. All text is HTML-escaped first; only the
 * markup generated here can produce tags.
 */
const esc = (s) =>
  s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;');

import { highlight } from './highlight.js';
import { customEmoji } from './custom-emoji.js';

/** Identifiants des équipes dont je fais partie : leur mention me concerne. */
let myTeams = new Set();
export function setMyTeams(handles) {
  myTeams = new Set(handles.filter(Boolean).map((h) => h.toLowerCase()));
}

export function renderMarkdown(text, myUsername = '') {
  const slots = [];
  const keep = (html) => `\u0000${slots.push(html) - 1}\u0000`;
  // Le caractère nul sert de repère interne : il est retiré du texte reçu, pour qu'on ne puisse pas en forger un.
  text = text.replace(/\u0000/g, '');

  // Blocs de code ```...```
  let s = text.replace(/```([\w+#-]*)\n?([\s\S]*?)```/g, (_, lang, code) =>
    keep(`<pre><code>${highlight(code.replace(/^\n|\n$/g, ''), lang)}</code></pre>`));
  // Code en ligne `...`
  s = s.replace(/`([^`\n]+)`/g, (_, code) => keep(`<code>${esc(code)}</code>`));
  // Liens avec un texte : [texte](https://…) (produits par l'éditeur visuel)
  s = s.replace(/\[([^\]\n]{1,300})\]\((https?:\/\/[^\s()<>"\u0000]+)\)/g, (_, label, url) =>
    keep(`<a href="${esc(url)}" target="_blank" rel="noopener noreferrer">${esc(label)}</a>`));
  // Liens
  s = s.replace(/\bhttps?:\/\/[^\s<>"\u0000]+/g, (url) => {
    const trail = url.match(/[.,;:!?)\]]+$/)?.[0] ?? '';
    const clean = trail ? url.slice(0, -trail.length) : url;
    return keep(`<a href="${esc(clean)}" target="_blank" rel="noopener noreferrer">${esc(clean)}</a>`) + trail;
  });

  // Emoji personnalisés :nom:
  s = s.replace(/:([a-z0-9_-]{2,40}):/g, (all, name) =>
    (customEmoji[name] ? keep(`<img class="custom-emoji" src="${esc(customEmoji[name])}" alt=":${name}:" title=":${name}:" />`) : all));

  s = esc(s);

  // Mentions
  s = s.replace(/(^|[^\p{L}\p{N}_@&])@([a-z0-9._-]{2,32})/giu, (all, pre, name) => {
    const n = name.replace(/\.+$/, '');
    const rest = name.slice(n.length);
    const me = n.toLowerCase() === myUsername.toLowerCase() || ['all', 'here', 'tous'].includes(n.toLowerCase()) || myTeams.has(n.toLowerCase());
    return `${pre}${keep(`<span class="mention${me ? ' mention-me' : ''}">@${n}</span>`)}${rest}`;
  });

  // Emphase
  s = s
    .replace(/\*\*(?=\S)([\s\S]*?\S)\*\*/g, '<strong>$1</strong>')
    .replace(/(^|[^\w*])\*(?=\S)([^*\n]*?\S)\*(?!\w)/g, '$1<em>$2</em>')
    .replace(/(^|[^\w])_(?=\S)([^_\n]*?\S)_(?!\w)/g, '$1<em>$2</em>')
    .replace(/~~(?=\S)([^~\n]*?\S)~~/g, '<del>$1</del>');

  // Blocs ligne par ligne : titres (# ), listes (- , * , 1. ), citations (> ), texte.
  const out = [];
  let block = null; // { kind: 'quote' | 'ul' | 'ol', items: [] }
  let para = []; // lignes de texte ordinaires consécutives
  const flushBlock = () => {
    if (!block) return;
    if (block.kind === 'quote') out.push(`<blockquote>${block.items.join('<br>')}</blockquote>`);
    else out.push(`<${block.kind}>${block.items.map((i) => `<li>${i}</li>`).join('')}</${block.kind}>`);
    block = null;
  };
  const flushText = () => {
    if (para.length) out.push(para.join('<br>'));
    para = [];
  };
  const add = (kind, item) => {
    flushText();
    if (block?.kind !== kind) {
      flushBlock();
      block = { kind, items: [] };
    }
    block.items.push(item);
  };
  for (const line of s.split('\n')) {
    let m;
    if ((m = line.match(/^&gt; ?(.*)$/))) add('quote', m[1]);
    else if ((m = line.match(/^\s*[-*•] +(.+)$/))) add('ul', m[1]);
    else if ((m = line.match(/^\s*\d{1,3}[.)] +(.+)$/))) add('ol', m[1]);
    else if ((m = line.match(/^(#{1,3}) +(.+)$/))) {
      flushText();
      flushBlock();
      const level = m[1].length + 2; // # → h3, ## → h4, ### → h5 : discrets dans une conversation
      out.push(`<h${level} class="md-h">${m[2]}</h${level}>`);
    } else {
      flushBlock();
      para.push(line);
    }
  }
  flushBlock();
  flushText();
  s = out.join('');

  return s.replace(/\u0000(\d+)\u0000/g, (_, i) => slots[Number(i)]);
}

export function isEmojiOnly(text) {
  // Emoji personnalisés seuls : affichés en grand aussi.
  const withoutCustom = text.replace(/:([a-z0-9_-]{2,40}):/g, (all, name) => (customEmoji[name] ? '😀' : all));
  const t = withoutCustom.trim();
  return t.length > 0 && t.length <= 12 && /^(\p{Extended_Pictographic}|\p{Emoji_Component}|\s|‍|️)+$/u.test(t) && !/^[\d#*\s]+$/.test(t);
}
