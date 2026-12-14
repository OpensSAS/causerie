/**
 * Messages vocaux et vidéo : enregistrement dans le navigateur (MediaRecorder), sans rien installer.
 * Le résultat est un fichier ordinaire, envoyé comme une pièce jointe.
 */

import { t } from './i18n.js';

// Formats essayés dans l'ordre : WebM/Opus (Chrome, Edge, Firefox), puis MP4 (Safari).
const FORMATS = {
  audio: [['audio/webm;codecs=opus', 'audio/webm', 'webm'], ['audio/ogg;codecs=opus', 'audio/ogg', 'ogg'], ['audio/mp4', 'audio/mp4', 'm4a']],
  video: [['video/webm;codecs=vp8,opus', 'video/webm', 'webm'], ['video/webm', 'video/webm', 'webm'], ['video/mp4', 'video/mp4', 'mp4']],
};

export const canRecord = () => typeof window.MediaRecorder === 'function' && !!navigator.mediaDevices?.getUserMedia;

/** Message lisible quand le micro ou la caméra est refusé ou absent. */
export function mediaError(err, kind) {
  const video = kind === 'video';
  if (err?.name === 'NotAllowedError') {
    return video
      ? t('Accès à la caméra refusé : autorisez-le dans les réglages du navigateur ou du système.')
      : t('Accès au micro refusé : autorisez-le dans les réglages du navigateur ou du système.');
  }
  if (err?.name === 'NotFoundError') return video ? t('Aucune caméra trouvée.') : t('Aucun micro trouvé.');
  const erreur = err?.message ?? err;
  return video ? t("Impossible d'utiliser la caméra : {erreur}", { erreur }) : t("Impossible d'utiliser le micro : {erreur}", { erreur });
}

export async function openStream(kind) {
  return navigator.mediaDevices.getUserMedia(kind === 'video'
    ? { audio: true, video: { width: { ideal: 1280 }, height: { ideal: 720 }, facingMode: 'user' } }
    : { audio: true });
}

export const stopStream = (stream) => stream?.getTracks().forEach((t) => t.stop());

/**
 * Lance l'enregistrement d'un flux. `stop()` renvoie le fichier, `cancel()` jette tout.
 */
export function record(stream, kind) {
  const [mimeType, baseType, ext] = FORMATS[kind].find(([m]) => MediaRecorder.isTypeSupported(m)) ?? [undefined, `${kind}/webm`, 'webm'];
  const rec = new MediaRecorder(stream, mimeType ? { mimeType } : undefined);
  const chunks = [];
  const started = Date.now();
  rec.ondataavailable = (e) => e.data.size && chunks.push(e.data);
  rec.start(1000);
  return {
    started,
    stop: () => new Promise((resolve) => {
      rec.onstop = () => {
        const stamp = new Date().toISOString().slice(0, 19).replace('T', '_').replaceAll(':', '-');
        const name = `${kind === 'video' ? 'message-video' : 'message-vocal'}_${stamp}.${ext}`;
        resolve(new File(chunks, name, { type: baseType }));
      };
      rec.stop();
    }),
    cancel: () => {
      rec.onstop = null;
      if (rec.state !== 'inactive') rec.stop();
    },
  };
}

/** « 1:05 » à partir d'une durée en secondes. */
export const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
