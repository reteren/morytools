// Measure the home screen's layout at the fixed window size and write
// tools/home-layout.json for gen_textures.py (the baked home rack and the one-piece frame).
// Needs the review harness served by Vite on :1421 (npx vite --port 1421) and
// Microsoft Edge. Run: node tools/measure_home.mjs
import { spawn } from 'node:child_process'
import { writeFileSync, mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe'
const PORT = 9555
const URL = 'http://localhost:1421/.impeccable/review/polish-app.html'
const conf = JSON.parse((await import('node:fs')).readFileSync('src-tauri/tauri.conf.json', 'utf8'))
const { width, height } = conf.app.windows[0]

const profile = mkdtempSync(join(tmpdir(), 'mory-measure-'))
const edge = spawn(EDGE, [
  '--headless=new', '--disable-gpu', `--remote-debugging-port=${PORT}`, `--user-data-dir=${profile}`,
  `--window-size=${width},${height}`, 'about:blank',
])
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let target
for (let i = 0; i < 50 && !target; i++) {
  await sleep(200)
  try {
    const list = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()
    target = list.find((t) => t.type === 'page')
  } catch {}
}
const ws = new WebSocket(target.webSocketDebuggerUrl)
await new Promise((r) => ws.addEventListener('open', r, { once: true }))
let id = 0
const send = (method, params = {}) =>
  new Promise((resolve) => {
    const my = ++id
    const on = (e) => {
      const m = JSON.parse(e.data)
      if (m.id === my) { ws.removeEventListener('message', on); resolve(m.result) }
    }
    ws.addEventListener('message', on)
    ws.send(JSON.stringify({ id: my, method, params }))
  })
await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false })
await send('Page.navigate', { url: URL })
await sleep(4000)
const { result } = await send('Runtime.evaluate', {
  returnByValue: true,
  expression: `(() => {
    const rack = document.querySelector('.rack')
    const r = rack.getBoundingClientRect()
    const cards = [...rack.querySelectorAll('.grid > *')].map((c) => {
      const b = c.getBoundingClientRect()
      return { x: b.left - r.left, y: b.top - r.top, w: b.width, h: b.height }
    })
    const side = document.querySelector('.beam-v.frame').getBoundingClientRect()
    const bottom = document.querySelector('.beam-h.frame').getBoundingClientRect()
    const frame = { x: side.left, y: side.top, w: bottom.width, sideH: side.height, sideW: side.width,
      bottomH: bottom.height }
    return { window: { width: innerWidth, height: innerHeight }, rack: { w: r.width, h: r.height,
      scroll: rack.scrollHeight > rack.clientHeight + 1 }, cards, frame }
  })()`,
})
const layout = result.value
writeFileSync('tools/home-layout.json', JSON.stringify(layout, null, 1) + '\n')
console.log(JSON.stringify({ window: layout.window, rack: layout.rack, cards: layout.cards.length, frame: layout.frame }))
ws.close()
edge.kill()
