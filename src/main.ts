import { mount } from 'svelte'
import App from './App.svelte'
import QuickProgress from './quick/QuickProgress.svelte'
import './lib/styles/tokens.css'
import './lib/styles/global.css'
import './lib/styles/simple.css'
import { applyCachedDesign } from './lib/design.svelte'

// The skin first, so the first frame is already the right one (D-072).
applyCachedDesign()

// No WebView2 default menus (Back, Refresh, Print, Emoji, Paste…) anywhere,
// text fields included (the author, 2.3.6). Our own menus (timeline, PDF
// pages) still get the event: this only cancels the browser's default.
window.addEventListener('contextmenu', (e) => e.preventDefault(), { capture: true })

const target = document.getElementById('app')
if (!target) throw new Error('#app is missing from index.html')

// A quick action's progress window loads the same page with #quick
// (src-tauri/src/quick_window.rs).
export default mount(location.hash === '#quick' ? QuickProgress : App, { target })
