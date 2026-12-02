import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    // Forward API calls to farm-api in local dev (docker compose / cargo run -p farm-api).
    proxy: { '/v1': 'http://localhost:8080', '/health': 'http://localhost:8080' },
  },
})
