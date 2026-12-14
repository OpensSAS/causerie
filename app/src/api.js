/**
 * Accès au serveur Causerie.
 *
 * - Dans le navigateur, l'interface est servie par le serveur lui-même :
 *   adresses relatives et cookie de session.
 * - Dans l'application (Tauri, bureau et mobile), l'interface est locale :
 *   l'adresse du serveur est saisie à la connexion et un jeton est envoyé
 *   dans l'en-tête Authorization.
 */

import { t, ts } from './i18n.js';

export const isApp = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

const SERVER_KEY = 'causerie.server';
const TOKEN_KEY = 'causerie.token';

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

/** Adresse du serveur sans « / » final ('' = même origine). */
export function serverUrl() {
  return isApp ? localStorage.getItem(SERVER_KEY) || '' : '';
}

export function setServerUrl(url) {
  let clean = url.trim().replace(/\/+$/, '');
  if (clean && !/^https?:\/\//i.test(clean)) clean = `https://${clean}`;
  // Autre serveur : le jeton de l'ancien ne doit jamais lui être envoyé.
  if (clean !== (localStorage.getItem(SERVER_KEY) || '')) localStorage.removeItem(TOKEN_KEY);
  localStorage.setItem(SERVER_KEY, clean);
  return clean;
}

export function getToken() {
  return isApp ? localStorage.getItem(TOKEN_KEY) : null;
}

export function setToken(token) {
  if (token) localStorage.setItem(TOKEN_KEY, token);
  else localStorage.removeItem(TOKEN_KEY);
}

/** Adresse complète d'un chemin du serveur (fichiers joints notamment). */
export function absolute(path) {
  return /^https?:/i.test(path) ? path : serverUrl() + path;
}

async function request(method, url, body) {
  const opts = { method, headers: {}, credentials: isApp ? 'omit' : 'same-origin' };
  const token = getToken();
  if (token) opts.headers.Authorization = `Bearer ${token}`;
  if (body instanceof FormData) {
    opts.body = body;
  } else if (body !== undefined) {
    opts.headers['Content-Type'] = 'application/json';
    opts.body = JSON.stringify(body);
  }
  let res;
  try {
    res = await fetch(`${serverUrl()}/api${url}`, opts);
  } catch {
    throw new ApiError(0, t('Serveur injoignable'));
  }
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    if (res.status === 401 && api.onUnauthorized) api.onUnauthorized();
    throw new ApiError(res.status, ts(data.error) || t('Erreur {code}', { code: res.status }));
  }
  return data;
}

export const api = {
  onUnauthorized: null,
  get: (url) => request('GET', url),
  post: (url, body = {}) => request('POST', url, body),
  patch: (url, body = {}) => request('PATCH', url, body),
  put: (url, body = {}) => request('PUT', url, body),
  del: (url, body) => request('DELETE', url, body),
};

/** WebSocket avec reconnexion automatique. */
export function connectRealtime({ onEvent, onStatus }) {
  let ws;
  let closed = false;
  let delay = 1000;
  let timer;

  function wsUrl() {
    const base = serverUrl();
    if (base) return `${base.replace(/^http/i, 'ws')}/ws`;
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    return `${proto}://${location.host}/ws`;
  }

  function open() {
    ws = new WebSocket(wsUrl());
    ws.onopen = () => {
      const token = getToken();
      if (token) ws.send(JSON.stringify({ type: 'auth', token }));
    };
    ws.onmessage = (e) => {
      let ev;
      try {
        ev = JSON.parse(e.data);
      } catch {
        return;
      }
      if (ev.type === 'ready') {
        delay = 1000;
        onStatus(true);
        return;
      }
      onEvent(ev);
    };
    ws.onclose = (e) => {
      onStatus(false);
      if (closed) return;
      if (e.code === 4001) {
        api.onUnauthorized?.();
        return;
      }
      timer = setTimeout(open, delay);
      delay = Math.min(delay * 2, 15000);
    };
  }
  open();

  return {
    send(msg) {
      if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(msg));
    },
    close() {
      closed = true;
      clearTimeout(timer);
      ws?.close();
    },
  };
}
