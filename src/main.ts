import { mount } from 'svelte'
import App from './App.svelte'
import QuickProgress from './quick/QuickProgress.svelte'
import './lib/styles/tokens.css'
import './lib/styles/global.css'

const target = document.getElementById('app')
if (!target) throw new Error('#app is missing from index.html')

// A quick action's progress window loads the same page with #quick
// (src-tauri/src/quick_window.rs).
export default mount(location.hash === '#quick' ? QuickProgress : App, { target })
