import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';
const api = process.env.RH_API || 'http://127.0.0.1:8080';
export default defineConfig({
  plugins: [vue()],
  server: { proxy: { '/api': api, '/health': api } },
  preview: { proxy: { '/api': api, '/health': api } },
  build: { rollupOptions: { output: { manualChunks: { vue: ['vue', 'vue-router', 'pinia'] } } } },
});
