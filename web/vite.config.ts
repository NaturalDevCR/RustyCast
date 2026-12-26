import { svelte } from '@sveltejs/vite-plugin-svelte'
import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'vite'

const server = process.env.RUSTYCAST_URL ?? 'http://127.0.0.1:8000'

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  build: {
    rollupOptions: { input: ['index.html', 'public.html'] },
    // Browsers of the last years, which also excludes nothing that receives updates.
    target: 'es2022',
  },
  server: {
    proxy: {
      '/api': { target: server, ws: true },
      '/listen': server,
      '/hls': server,
    },
  },
})
