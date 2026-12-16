// GIF animés : recherche chez Giphy ou Klipy, depuis l'appareil (les deux fournisseurs l'exigent).
// Un GIF envoyé est l'adresse de l'image chez le fournisseur : elle n'est jamais modifiée ni recopiée.

const GIF_URL = /^https:\/\/(?:media\d*\.giphy\.com|i\.giphy\.com|static\d*\.klipy\.com)\/[^\s<>"']+$/;

/** Le message est-il seulement un GIF d'un fournisseur reconnu ? Renvoie son adresse, sinon null. */
export function gifOf(body) {
  const text = (body ?? '').trim();
  return GIF_URL.test(text) ? text : null;
}

const RATING = { strict: 'g', moyen: 'pg-13', aucun: 'r' };
const KLIPY_FILTER = { strict: 'high', moyen: 'medium', aucun: 'off' };

/** Identifiant stable et anonyme de l'appareil, demandé par Klipy. */
function deviceId() {
  let id = localStorage.getItem('causerie.gifId');
  if (!id) {
    id = crypto.randomUUID();
    localStorage.setItem('causerie.gifId', id);
  }
  return id;
}

async function getJson(url) {
  const r = await fetch(url);
  if (r.status === 429) throw new Error('quota');
  if (r.status === 401 || r.status === 403) throw new Error('cle');
  if (!r.ok) throw new Error(`http ${r.status}`);
  return r.json();
}

/**
 * Une page de GIF : tendances si `query` est vide.
 * Renvoie { gifs: [{ id, title, preview, width, height, url }], next } ; `next` : page suivante, ou null.
 */
export async function searchGifs({ provider, apiKey, filter }, query, page = 0, lang = 'fr') {
  const q = query.trim();
  const size = 24;
  if (provider === 'giphy') {
    const p = new URLSearchParams({ api_key: apiKey, limit: size, offset: page * size, rating: RATING[filter] ?? 'g' });
    if (q) {
      p.set('q', q.slice(0, 50));
      p.set('lang', lang);
    }
    const r = await getJson(`https://api.giphy.com/v1/gifs/${q ? 'search' : 'trending'}?${p}`);
    const gifs = (r.data ?? []).map((g) => {
      const small = g.images?.fixed_width ?? g.images?.fixed_width_small ?? g.images?.original;
      const full = g.images?.downsized_medium?.url ? g.images.downsized_medium : g.images?.original;
      return { id: g.id, title: g.title ?? '', preview: small?.webp || small?.url, width: Number(small?.width) || 200, height: Number(small?.height) || 150, url: full?.url };
    }).filter((g) => g.preview && g.url);
    const seen = (r.pagination?.offset ?? 0) + (r.pagination?.count ?? gifs.length);
    return { gifs, next: seen < (r.pagination?.total_count ?? 0) && gifs.length ? page + 1 : null };
  }
  if (provider === 'klipy') {
    const p = new URLSearchParams({ page: page + 1, per_page: size, customer_id: deviceId(), locale: lang === 'fr' ? 'fr' : 'us', content_filter: KLIPY_FILTER[filter] ?? 'high' });
    if (q) p.set('q', q);
    const r = await getJson(`https://api.klipy.com/api/v1/${encodeURIComponent(apiKey)}/gifs/${q ? 'search' : 'trending'}?${p}`);
    const gifs = (r.data?.data ?? []).map((g) => {
      const small = g.file?.sm?.webp ?? g.file?.sm?.gif ?? g.file?.xs?.webp ?? g.file?.md?.gif;
      const full = g.file?.md?.gif ?? g.file?.hd?.gif ?? g.file?.sm?.gif;
      return { id: g.id, title: g.title ?? '', preview: small?.url, width: small?.width || 200, height: small?.height || 150, url: full?.url };
    }).filter((g) => g.preview && g.url);
    return { gifs, next: r.data?.has_next && gifs.length ? page + 1 : null };
  }
  return { gifs: [], next: null };
}
