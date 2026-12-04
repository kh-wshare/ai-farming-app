import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// Forward API calls to farm-api in local dev (docker compose / cargo run -p farm-api);
// API_PROXY points them at another one, e.g. API_PROXY=http://localhost:8090.
const api = process.env.API_PROXY ?? 'http://localhost:8080'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    proxy: { '/v1': api, '/health': api },
  },
  preview: {
    proxy: { '/v1': api, '/health': api },
  },
})
