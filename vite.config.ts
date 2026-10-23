import { defineConfig } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

// The version shown in Settings → About comes from tauri.conf.json, which is
// the file the installer reads its own version from (pattern from Rebuffer).
const appVersion: string = JSON.parse(
  readFileSync(resolve(import.meta.dirname, 'src-tauri/tauri.conf.json'), 'utf-8'),
).version

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  define: {
    __APP_VERSION__: JSON.stringify(appVersion),
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**', '**/crates/**', '**/target/**'] },
  },
  build: {
    target: 'chrome105',
  },
})
