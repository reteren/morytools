import { defineConfig, type Plugin } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { resolve } from 'node:path'

// The installer's page (setup/, D-091): the app's own stylesheets and
// components, built into target/setup-ui and packed into morytools-setup.exe
// by crates/mory-setup/build.rs. tools/build-installer.mjs runs it.

/**
 * The home screen's rust field and garage door (3.4 MB of the 4.2 MB of
 * Foundry textures) have no place in the installer window: their url() in
 * tokens.css become `none` here, so they are not packed into the exe.
 */
function dropHomeTextures(): Plugin {
  return {
    name: 'setup-drop-home-textures',
    enforce: 'pre',
    transform(code, id) {
      if (!id.split('?')[0]!.replace(/\\/g, '/').endsWith('/src/lib/styles/tokens.css')) return null
      return code.replace(/url\('\.\.\/\.\.\/assets\/foundry\/(rack-home|garage-door)\.png'\)/g, 'none')
    },
  }
}

export default defineConfig({
  root: resolve(import.meta.dirname, 'setup'),
  base: './',
  plugins: [dropHomeTextures(), svelte()],
  clearScreen: false,
  publicDir: false,
  build: {
    target: 'chrome105',
    outDir: resolve(import.meta.dirname, 'target/setup-ui'),
    emptyOutDir: true,
  },
})
