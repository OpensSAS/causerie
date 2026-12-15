// Largeur de la fenêtre : au-delà du téléphone, l'application affiche une barre en haut.
import { ref } from 'vue';

const query = window.matchMedia('(min-width: 761px)');
export const wide = ref(query.matches);
query.addEventListener('change', (e) => (wide.value = e.matches));
