<script setup>
// Poignée entre deux colonnes : on la tire pour changer la largeur de la colonne voisine.
// La largeur est gardée sur cet appareil (elle dépend de la taille de l'écran, pas du compte).
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';
import { columns, setColumn, COLUMN_LIMITS } from '../columns.js';

const props = defineProps({ side: { type: String, required: true } }); // 'left' : menu ; 'right' : panneau
const { t } = useI18n();
const limits = computed(() => COLUMN_LIMITS[props.side]);
const width = computed(() => columns[props.side]);

function onDown(e) {
  if (e.button !== 0) return;
  e.preventDefault();
  const startX = e.clientX;
  const startWidth = width.value;
  const direction = props.side === 'left' ? 1 : -1;
  document.body.classList.add('col-resizing');
  // Écoute sur la fenêtre : le pointeur quitte la poignée dès qu'il bouge.
  const onMove = (ev) => setColumn(props.side, startWidth + direction * (ev.clientX - startX), false);
  const onUp = () => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('pointercancel', onUp);
    window.removeEventListener('blur', onUp);
    document.body.classList.remove('col-resizing');
    setColumn(props.side, width.value);
  };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onUp);
  window.addEventListener('blur', onUp);
}
function onKey(e) {
  const step = e.shiftKey ? 40 : 10;
  const grow = props.side === 'left' ? 'ArrowRight' : 'ArrowLeft';
  const shrink = props.side === 'left' ? 'ArrowLeft' : 'ArrowRight';
  if (e.key === grow) setColumn(props.side, width.value + step);
  else if (e.key === shrink) setColumn(props.side, width.value - step);
  else if (e.key === 'Home') setColumn(props.side, limits.value.min);
  else if (e.key === 'End') setColumn(props.side, limits.value.max);
  else if (e.key === 'Enter') setColumn(props.side, null);
  else return;
  e.preventDefault();
}
</script>

<template>
  <div class="col-resizer" :class="side" role="separator" aria-orientation="vertical" tabindex="0"
    :aria-label="side === 'left' ? t('Largeur du menu') : t('Largeur du panneau')"
    :aria-valuenow="width" :aria-valuemin="limits.min" :aria-valuemax="limits.max"
    :title="t('Glisser pour ajuster la largeur, double-clic pour la rétablir')"
    @pointerdown="onDown" @dblclick="setColumn(side, null)" @keydown="onKey" />
</template>
