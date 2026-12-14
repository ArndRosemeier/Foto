import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { resolve } from 'node:path';

// Two pages: the desktop UI (index.html) and the phone import page (phone.html).
// `npm run dev` proxies the API to a running `foto` server.
const server = 'http://127.0.0.1:47321';

export default defineConfig({
  plugins: [svelte()],
  build: {
    target: 'es2020',
    rollupOptions: {
      input: { index: resolve(__dirname, 'index.html'), phone: resolve(__dirname, 'phone.html') },
    },
  },
  server: { proxy: { '/api': server, '/m': server } },
});
