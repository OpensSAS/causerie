import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';

// En développement, l'API est relayée vers le serveur Rust.
const target = process.env.API_URL || 'http://localhost:3000';

export default defineConfig({
  plugins: [vue()],
  // Tauri : chemins relatifs et pas de nettoyage de l'écran pendant `tauri dev`.
  base: './',
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      '/api': { target, changeOrigin: false },
      '/ws': { target, ws: true, changeOrigin: false },
    },
  },
  build: { target: 'es2022' },
});
