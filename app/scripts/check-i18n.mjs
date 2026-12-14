// Contrôle des traductions : `node scripts/check-i18n.mjs` (depuis app/).
// - chaque texte passé à t('…') ou keypath="…" a une traduction dans chaque langue ;
// - chaque clé et chaque traduction est un message vue-i18n valide (accolades, @, |) ;
// - une traduction garde les mêmes variables et le même nombre de formes de pluriel ;
// - une même clé n'a pas deux traductions différentes selon le fichier.
import fs from 'node:fs';
import path from 'node:path';
import { createI18n } from 'vue-i18n';

const SRC = 'src';
const walk = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
  e.isDirectory() ? (e.name === 'locales' ? [] : walk(path.join(dir, e.name))) : /\.(vue|js)$/.test(e.name) && e.name !== 'i18n.js' ? [path.join(dir, e.name)] : []);

// Textes utilisés dans le code.
const used = new Map(); // clé -> premier fichier
const unescape = (s, q) => s.replace(/\\(u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|.)/gs, (m, c) =>
  c[0] === 'u' || c[0] === 'x' ? String.fromCharCode(parseInt(c.slice(1), 16)) : c === 'n' ? '\n' : c === 't' ? '\t' : c);
const dynamic = [];
for (const file of walk(SRC)) {
  const text = fs.readFileSync(file, 'utf8');
  for (const m of text.matchAll(/(?<![\w$.])t\(\s*(?:'((?:[^'\\\n]|\\.)*)'|"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`|([^)\s]))/g)) {
    if (m[4] !== undefined) {
      dynamic.push(`${file}: t(${text.slice(m.index + 2, m.index + 40).split('\n')[0]}…`);
      continue;
    }
    const raw = m[1] ?? m[2] ?? m[3];
    if (m[3] !== undefined && raw.includes('${')) {
      console.log(`ERREUR ${file}: t() avec un gabarit \${…} : utiliser une variable {nom} — ${raw.slice(0, 60)}`);
      process.exitCode = 1;
      continue;
    }
    // Dans un attribut de gabarit Vue, les guillemets doubles sont écrits &quot;.
    const key = unescape(raw).replace(/&quot;/g, '"').replace(/&amp;/g, '&');
    if (!used.has(key)) used.set(key, file);
  }
  for (const m of text.matchAll(/keypath="([^"]*)"/g)) {
    const key = m[1].replace(/&quot;/g, '"').replace(/&amp;/g, '&');
    if (!used.has(key)) used.set(key, file);
  }
}

const vars = (s) => [...s.matchAll(/\{\s*([A-Za-z_][\w]*)\s*\}/g)].map((m) => m[1]).sort().join(',');
const forms = (s) => s.replace(/\{'\|'\}/g, '').split('|').length;
let errors = 0;
const err = (msg) => { console.log('ERREUR ' + msg); errors++; };

const LOCALES = path.join(SRC, 'locales');
for (const lang of fs.readdirSync(LOCALES)) {
  const table = new Map();
  for (const f of fs.readdirSync(path.join(LOCALES, lang))) {
    const data = JSON.parse(fs.readFileSync(path.join(LOCALES, lang, f), 'utf8'));
    for (const [k, v] of Object.entries(data)) {
      if (typeof v !== 'string') err(`${lang}/${f}: « ${k} » n'est pas un texte`);
      else if (table.has(k) && table.get(k).v !== v) err(`${lang}: « ${k} » traduit de deux façons (${table.get(k).f}: « ${table.get(k).v} » / ${f}: « ${v} »)`);
      else table.set(k, { v, f });
    }
  }
  const messages = Object.fromEntries([...table].map(([k, { v }]) => [k, v]));
  const i18n = createI18n({ legacy: false, locale: lang, fallbackLocale: 'fr', fallbackFormat: true, missingWarn: false, fallbackWarn: false, messages: { fr: {}, [lang]: messages } });
  const named = new Proxy({}, { get: (_, p) => (typeof p === 'string' ? `<${p}>` : undefined), has: () => true });
  for (const [key, file] of used) {
    for (const loc of ['fr', lang]) {
      i18n.global.locale.value = loc;
      try {
        for (const n of [1, 2]) i18n.global.t(key, { ...Object.fromEntries(vars(key).split(',').filter(Boolean).map((v) => [v, `<${v}>`])), n }, n);
      } catch (e) {
        err(`${file}: message invalide en ${loc} « ${key} » : ${String(e.message).split('\n')[0]}`);
      }
    }
    if (!table.has(key)) err(`${lang}: traduction manquante pour « ${key} » (${file})`);
    else {
      const v = table.get(key).v;
      if (vars(v) !== vars(key)) err(`${lang}: variables différentes « ${key} » -> « ${v} »`);
      if (forms(v) !== forms(key)) err(`${lang}: formes de pluriel différentes « ${key} » -> « ${v} »`);
    }
  }
  void named;
  const unused = [...table.keys()].filter((k) => !used.has(k));
  console.log(`${lang}: ${table.size} traductions, ${used.size} textes utilisés, ${unused.length} traductions inutilisées`);
  for (const k of unused.slice(0, 40)) console.log(`  inutilisée : « ${k} » (${table.get(k).f})`);
}
if (dynamic.length) {
  console.log(`\n${dynamic.length} appel(s) t() avec une clé calculée (à vérifier à la main) :`);
  for (const d of dynamic) console.log('  ' + d);
}
console.log(errors ? `\n${errors} erreur(s)` : '\nTraductions cohérentes');
if (errors) process.exitCode = 1;
