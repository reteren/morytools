// The installer's page (D-091): the app's own Foundry stylesheets, one
// component. Served from inside morytools-setup.exe (crates/mory-setup).
import { mount } from 'svelte'
import '../src/lib/styles/tokens.css'
import '../src/lib/styles/global.css'
import Setup from './Setup.svelte'

// No WebView2 menus (Back, Refresh, Print…): this is a window, not a page.
window.addEventListener('contextmenu', (e) => e.preventDefault(), { capture: true })

const target = document.getElementById('app')
if (!target) throw new Error('#app is missing from index.html')

export default mount(Setup, { target })
