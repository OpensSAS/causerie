/**
 * Coloration légère des blocs de code, sans dépendance : commentaires, chaînes,
 * nombres et mots-clés des langages courants. Le texte est échappé ici ;
 * seules les balises <span class="tk-…"> produites ici sont du HTML.
 */
const esc = (s) =>
  s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;');

const KEYWORDS = new Set(`
abstract and as async await break case catch class const continue def default del delete do elif else enum export
extends false final finally fn for foreach from func function go if impl import in instanceof interface is let loop
match mod mut new nil none not null or package pass private protected pub public raise readonly return self static
struct super switch this throw throws true try type typeof undefined use using var void where while with yield
True False None echo fi then esac done function local
select insert update delete from where join left right inner outer on group by order having limit offset into values
set create table alter drop index primary key foreign references not null default and or as distinct union
`.trim().split(/\s+/));
// Le SQL s'écrit souvent en majuscules.
const isKeyword = (w, lang) => KEYWORDS.has(w) || (lang === 'sql' && KEYWORDS.has(w.toLowerCase()));

// Langages où # commence un commentaire.
const HASH = new Set(['py', 'python', 'sh', 'bash', 'zsh', 'shell', 'yaml', 'yml', 'rb', 'ruby', 'toml', 'ini', 'conf',
  'ps1', 'powershell', 'r', 'perl', 'pl', 'dockerfile', 'makefile', 'env']);
// Langages où -- commence un commentaire.
const DASH = new Set(['sql', 'lua', 'haskell', 'hs']);

export function highlight(code, lang = '') {
  lang = lang.toLowerCase();
  const parts = [
    String.raw`\/\*[\s\S]*?(?:\*\/|$)`, // commentaire bloc
    lang === 'html' || lang === 'xml' || lang === 'vue' ? String.raw`<!--[\s\S]*?(?:-->|$)` : null,
    // « // » seulement en début de ligne ou après un espace (sinon les adresses https:// seraient prises).
    lang !== 'css' && !HASH.has(lang) && !DASH.has(lang) ? String.raw`(?<![^\s])\/\/[^\n]*` : null,
    HASH.has(lang) ? String.raw`#[^\n]*` : null,
    DASH.has(lang) ? String.raw`--[^\n]*` : null,
  ].filter(Boolean);
  const re = new RegExp(
    `(${parts.join('|')})` + // 1 commentaire
    String.raw`|("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|\`(?:\\.|[^\`\\])*\`)` + // 2 chaîne
    String.raw`|\b(0x[\da-f]+|\d+(?:\.\d+)?(?:e[+-]?\d+)?)\b` + // 3 nombre
    String.raw`|([A-Za-z_$][\w$]*)`, // 4 mot
    'gi',
  );
  let out = '';
  let last = 0;
  for (const m of code.matchAll(re)) {
    out += esc(code.slice(last, m.index));
    last = m.index + m[0].length;
    const [all, comment, str, num, word] = m;
    if (comment) out += `<span class="tk-c">${esc(all)}</span>`;
    else if (str) out += `<span class="tk-s">${esc(all)}</span>`;
    else if (num) out += `<span class="tk-n">${esc(all)}</span>`;
    else if (word && isKeyword(word, lang)) out += `<span class="tk-k">${esc(all)}</span>`;
    else out += esc(all);
  }
  return out + esc(code.slice(last));
}
