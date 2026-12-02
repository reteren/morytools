import { mkdir, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createServer } from 'vite'
import { mockTauri, toolPhases } from './mock.mjs'

const root = fileURLToPath(new URL('../../', import.meta.url))
const out = join(root, 'target', 'webkit-check')
const require = createRequire(import.meta.url)
const pwPath = process.env.MORY_PLAYWRIGHT
const pw = require(pwPath ? resolve(pwPath) : 'playwright')
const viewport = { width: 1180, height: 810 }
const tools = Object.entries(toolPhases).map(([id, phase]) => ({ id, phase, status: 'preview' }))
const screens = ['home', 'settings', ...Object.keys(toolPhases)]
const selected = process.env.MORY_CHECK_SCREENS?.split(',') ?? screens
if (selected.some((screen) => !screens.includes(screen))) throw new Error('Unknown screen in MORY_CHECK_SCREENS')
const withoutPictures = new Set(['settings', 'font-maker', 'downloader'])
const mode = process.argv[2] ?? 'all'
if (!['ui', 'editor', 'all', 'scrollbars'].includes(mode)) throw new Error('Use ui, editor, all or scrollbars')

await mkdir(out, { recursive: true })
const server = await createServer({
  root,
  cacheDir: join(out, 'vite-cache'),
  server: { host: '127.0.0.1', port: 0, hmr: false, watch: null },
})

function observe(page) {
  const events = []
  page.on('pageerror', (error) => events.push({ kind: 'pageerror', text: error.message, stack: error.stack }))
  page.on('console', (msg) => events.push({ kind: 'console', level: msg.type(), text: msg.text(), at: msg.location() }))
  page.on('requestfailed', (request) => events.push({ kind: 'requestfailed', url: request.url(), text: request.failure()?.errorText }))
  page.on('response', (response) => {
    if (response.status() >= 400) events.push({ kind: 'http', url: response.url(), status: response.status() })
  })
  return events
}

async function openContext(browser, base) {
  const context = await browser.newContext({ viewport, deviceScaleFactor: 1, locale: 'en-US',
    reducedMotion: 'reduce', serviceWorkers: 'block' })
  await context.route('**/*', async (route) => {
    const url = route.request().url()
    if (url.startsWith(`${base}/`) || url.startsWith('data:') || url.startsWith('blob:')) await route.continue()
    else await route.abort('blockedbyclient')
  })
  return context
}

function measureScreen() {
  const rect = (el) => {
    const { x, y, width, height } = el.getBoundingClientRect()
    return [x, y, width, height]
  }
  const label = (el) => (el.getAttribute('aria-label') || el.title || el.placeholder || el.textContent || '')
    .replace(/\s+/g, ' ').trim()
  const controls = []
  const occurrences = new Map()
  const tags = 'button, input, select, textarea, summary, a[href], [role=button], [role=slider], [role=tab], [role=checkbox], [contenteditable=true]'
  for (const el of document.querySelectorAll(tags)) {
    const closed = el.closest('details:not([open])')
    if (closed && !closed.querySelector(':scope > summary')?.contains(el)) continue
    const box = rect(el)
    const css = getComputedStyle(el)
    if (!box[2] || !box[3] || css.visibility === 'hidden') continue
    const classes = Array.from(el.classList).filter((name) => !name.startsWith('svelte-')).join('.')
    const key = [el.localName, el.getAttribute('type'), el.getAttribute('role'), classes, label(el)].join('|')
    const count = (occurrences.get(key) ?? 0) + 1
    occurrences.set(key, count)
    controls.push({ key: `${key}|${count}`, rect: box, display: css.display, font: css.fontFamily,
      disabled: Boolean(el.disabled || el.getAttribute('aria-disabled') === 'true') })
  }
  const media = [...document.querySelectorAll('img, canvas')].filter((el) => rect(el)[2] && rect(el)[3]).map((el) => ({
    type: el.tagName, className: el.className, rect: rect(el), image: el.src === window.__webkitCheck.imageUrl,
    size: el.tagName === 'IMG' ? [el.naturalWidth, el.naturalHeight] : [el.width, el.height],
  }))
  const layout = [...document.querySelectorAll('.yard, .rack, .home .grid, .chars, .cells, .symbols, .keys')]
    .filter((el) => el.clientWidth).map((el) => {
      const css = getComputedStyle(el)
      return { className: el.className, rect: rect(el), clientWidth: el.clientWidth, scrollHeight: el.scrollHeight,
        columns: css.gridTemplateColumns, rows: css.gridTemplateRows, zoom: css.zoom, overflowY: css.overflowY }
    })
  const { commands, unhandled, assets, windowErrors } = window.__webkitCheck
  return { viewport: [innerWidth, innerHeight], design: document.documentElement.dataset.design,
    userAgent: navigator.userAgent, controls, media, layout, commands, unhandled, assets, windowErrors,
    toasts: Array.from(document.querySelectorAll('.toast'), (el) => el.textContent.trim()) }
}

async function capture(browser, engine, base, design, screen, loaded) {
  const context = await openContext(browser, base)
  const slug = loaded ? `${screen}-image` : screen
  const dir = join(out, engine, design)
  await mkdir(dir, { recursive: true })
  try {
    await context.addInitScript(mockTauri, { tools, design, screen, loaded })
    const page = await context.newPage()
    const events = observe(page)
    page.setDefaultTimeout(30000)
    const ready = `html[data-design="${design}"]`
    let error = null
    try {
      await page.goto(base, { waitUntil: 'commit' })
      await page.locator(ready).waitFor({ state: 'attached' })
      if (screen === 'settings') await page.getByRole('button', { name: 'Settings', exact: true }).click()
      else if (screen !== 'home') await page.locator('.tool-slot:not([hidden]) .body > :visible').first().waitFor()
      await page.evaluate(async () => {
        await document.fonts.ready
        let previous = -1
        for (let i = 0; i < 8; i++) {
          await new Promise((done) => setTimeout(done, 200))
          const current = window.__webkitCheck.commands.length
          if (current === previous && [...document.images].every((image) => image.complete)) break
          previous = current
        }
      })
      await page.mouse.move(1179, 809)
    } catch (failure) {
      error = String(failure)
    }
    await page.screenshot({ path: join(dir, `${slug}.png`), animations: 'disabled', timeout: 10000 })
    const metrics = await page.evaluate(measureScreen)
    await writeFile(join(dir, `${slug}.json`), JSON.stringify({ ...metrics, browser: browser.version(), error, events }, null, 2))
    console.log(`${engine}/${design}/${slug}: ${metrics.controls.length} controls, ${metrics.unhandled.length} unhandled IPC${error ? ', capture error' : ''}`)
  } finally {
    await context.close()
  }
}

async function runEditor(browser, engine, base) {
  const dir = join(out, engine, 'editor-pixels')
  await mkdir(dir, { recursive: true })
  const context = await openContext(browser, base)
  try {
    const page = await context.newPage()
    const events = observe(page)
    // The empty HTML response gives the probe the same origin and Vite modules as the app.
    await page.route(`${base}/__editor-check`, (route) => route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>Editor pixel check</title>' }))
    await page.goto(`${base}/__editor-check`)
    const result = await page.evaluate(async (url) => (await import(url)).runEditorProbes(), `${base}/tools/webkit-check/editor.mjs`)
    for (const [name, info] of Object.entries(result.cases)) {
      if (!info.png) continue
      await writeFile(join(dir, `${name}.png`), Buffer.from(info.png.split(',')[1], 'base64'))
      await writeFile(join(dir, `${name}.rgba`), Buffer.from(info.rgba))
      delete info.png
      delete info.rgba
    }
    await page.screenshot({ path: join(dir, 'sheet.png') })
    await writeFile(join(dir, 'metrics.json'), JSON.stringify({ ...result, browser: browser.version(), events }, null, 2))
  } finally {
    await context.close()
  }
}

try {
  await server.listen()
  const base = `http://127.0.0.1:${server.httpServer.address().port}`
  console.log(`Vite ${base}, artifacts in ${out}`)
  const diagnostic = mode === 'scrollbars'
  const engines = diagnostic ? ['chromium'] : ['chromium', 'webkit']
  const outcomes = await Promise.allSettled(engines.map(async (engine) => {
    const browser = await pw[engine].launch({ headless: true, timeout: 20000,
      ...(diagnostic && { ignoreDefaultArgs: ['--hide-scrollbars'] }) })
    try {
      if (mode !== 'editor') {
        for (const design of ['foundry', 'simple']) {
          for (const screen of diagnostic ? ['home', 'font-maker', 'text-styler', 'repix'] : selected) {
            const dir = diagnostic ? 'chromium-scrollbars' : engine
            await capture(browser, dir, base, design, screen, false)
            if (!withoutPictures.has(screen)) await capture(browser, dir, base, design, screen, true)
          }
        }
      }
      if (mode === 'all' || mode === 'editor') await runEditor(browser, engine, base)
    } finally {
      await browser.close()
    }
  }))
  if (outcomes.some((result) => result.status === 'rejected')) {
    throw new AggregateError(outcomes.filter((result) => result.status === 'rejected').map((result) => result.reason))
  }
} finally {
  await server.close()
}
