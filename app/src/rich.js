/**
 * Passage entre l'éditeur visuel (TipTap) et le Markdown simple que stocke le serveur.
 * Le Markdown reste le format des messages : recherche, notifications, anciens messages
 * et intégrations (webhooks, MCP) le lisent tel quel.
 */
import { renderMarkdown } from './markdown.js';

// Ordre d'ouverture des marques : la plus « extérieure » d'abord, le code toujours au centre.
const MARK_ORDER = ['link', 'bold', 'italic', 'strike', 'code'];
const OPEN = { bold: '**', italic: '_', strike: '~~', code: '`', link: '[' };
const close = (m) => (m.type === 'link' ? `](${m.attrs?.href ?? ''})` : OPEN[m.type]);
const sameMark = (a, b) => a.type === b.type && (a.type !== 'link' || a.attrs?.href === b.attrs?.href);

/** Contenu en ligne (texte, marques, retours à la ligne) vers Markdown. */
function inline(nodes = []) {
  let out = '';
  let stack = [];
  let pending = ''; // espaces de fin, placés après la fermeture des marques
  const closeTo = (k) => {
    while (stack.length > k) out += close(stack.pop());
  };
  for (const n of nodes) {
    if (n.type === 'hardBreak') {
      closeTo(0);
      out += `${pending}\n`;
      pending = '';
      continue;
    }
    const text = n.text ?? '';
    const marks = (n.marks ?? [])
      .filter((m) => MARK_ORDER.includes(m.type))
      .sort((a, b) => MARK_ORDER.indexOf(a.type) - MARK_ORDER.indexOf(b.type));
    const [, lead, core, trail] = text.match(/^(\s*)([\s\S]*?)(\s*)$/);
    if (!core) {
      pending += text;
      continue;
    }
    let k = 0;
    while (k < stack.length && k < marks.length && sameMark(stack[k], marks[k])) k++;
    if (k < stack.length) closeTo(k);
    out += pending;
    pending = '';
    if (k < marks.length) {
      out += lead;
      for (const m of marks.slice(k)) {
        out += OPEN[m.type];
        stack.push(m);
      }
    } else {
      out += lead;
    }
    out += core;
    pending = trail;
  }
  closeTo(0);
  return out + pending;
}

function block(node, prefix = '') {
  const c = node.content ?? [];
  switch (node.type) {
    case 'paragraph':
      return [inline(c)];
    case 'heading':
      return [`${'#'.repeat(Math.min(node.attrs?.level ?? 1, 3))} ${inline(c)}`];
    case 'codeBlock': {
      const lang = node.attrs?.language ?? '';
      return ['```' + lang, c.map((t) => t.text ?? '').join(''), '```'];
    }
    case 'blockquote':
      return c.flatMap((b) => block(b)).map((l) => `> ${l}`);
    case 'bulletList':
    case 'orderedList': {
      const start = node.attrs?.start ?? 1;
      return c.flatMap((item, i) => {
        const marker = node.type === 'bulletList' ? '- ' : `${start + i}. `;
        const lines = (item.content ?? []).flatMap((b) => block(b, `${prefix}  `));
        return lines.map((l, j) => (j === 0 ? `${prefix}${marker}${l}` : l.startsWith(prefix) ? l : `${prefix}  ${l}`));
      });
    }
    default:
      return c.length ? [inline(c)] : [];
  }
}

/** Document de l'éditeur (JSON) vers le Markdown envoyé au serveur. */
export function docToMarkdown(doc) {
  const lines = (doc?.content ?? []).flatMap((b) => block(b));
  return lines.join('\n').replace(/^\n+|\s+$/g, '');
}

/** Markdown (brouillon, message à modifier) vers le HTML que l'éditeur sait lire. */
export function markdownToEditorHtml(md) {
  if (!md) return '';
  // Les titres sont affichés en h3-h5 dans la conversation, mais l'éditeur utilise h1-h3.
  return renderMarkdown(md)
    .replace(/<(\/?)h([345])( class="md-h")?>/g, (_, s, n) => `<${s}h${n - 2}>`)
    .replace(/<span class="mention[^"]*">(@[^<]+)<\/span>/g, '$1');
}
