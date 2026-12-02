// Checks in the system Safari (the WebKit that WKWebView uses) whether Canvas 2D
// `filter` works: Editor's colour profiles and gradient maps depend on it, and
// Playwright's WebKit on Windows ignores it (docs/MACOS.md, stage 1).
//
// macOS only. Run `sudo safaridriver --enable` once, then:
//   node tools/webkit-check/safari-filter.mjs
// Prints JSON and writes target/webkit-check/safari-filter.json. Never fails on
// the result itself: the answer is data for the port, not a test.

import { spawn } from 'node:child_process'
import { createServer } from 'node:http'
import { mkdir, writeFile } from 'node:fs/promises'

const DRIVER_PORT = 4444

const probe = () => {
  const source = document.createElement('canvas')
  source.width = 4
  source.height = 4
  const s = source.getContext('2d')
  s.fillStyle = 'rgb(200, 50, 10)'
  s.fillRect(0, 0, 4, 4)
  // Each step reports its own exception: one failing filter must not hide the others.
  const run = (filter) => {
    let step = 'create'
    try {
      const out = document.createElement('canvas')
      out.width = 4
      out.height = 4
      const g = out.getContext('2d')
      step = 'set filter'
      g.filter = filter
      const kept = g.filter
      step = 'drawImage'
      g.drawImage(source, 0, 0)
      step = 'fillRect'
      // A second way in: a filtered fill, in case drawImage is what fails.
      const f = document.createElement('canvas')
      f.width = 4
      f.height = 4
      const h = f.getContext('2d')
      h.filter = filter
      h.fillStyle = 'rgb(200, 50, 10)'
      h.fillRect(0, 0, 4, 4)
      step = 'getImageData'
      return {
        kept,
        pixel: Array.from(g.getImageData(1, 1, 1, 1).data),
        fillPixel: Array.from(h.getImageData(1, 1, 1, 1).data),
      }
    } catch (e) {
      return { step, error: `${e.name}: ${e.message}`, pixel: [] }
    }
  }
  // The same kind of SVG filter Editor builds: a colour matrix by url(#id).
  document.body.insertAdjacentHTML(
    'beforeend',
    '<svg width="0" height="0" style="position:absolute"><filter id="green" color-interpolation-filters="sRGB">' +
      '<feColorMatrix type="matrix" values="0 0 0 0 0  0 0 0 0 1  0 0 0 0 0  0 0 0 1 0"/></filter></svg>',
  )
  return {
    userAgent: navigator.userAgent,
    hasFilter: 'filter' in CanvasRenderingContext2D.prototype,
    none: run('none'),
    invert: { want: [55, 205, 245, 255], ...run('invert(1)') },
    svgUrl: { want: [0, 255, 0, 255], ...run('url(#green)') },
  }
}

const page = '<!doctype html><meta charset="utf-8"><title>filter</title><body></body>'
const server = createServer((_, res) => res.writeHead(200, { 'content-type': 'text/html' }).end(page))
await new Promise((ok) => server.listen(0, '127.0.0.1', ok))
const url = `http://127.0.0.1:${server.address().port}/`

const driver = spawn('safaridriver', ['-p', String(DRIVER_PORT)], { stdio: 'inherit' })
const call = async (method, path, body) => {
  const res = await fetch(`http://127.0.0.1:${DRIVER_PORT}${path}`, {
    method,
    headers: { 'content-type': 'application/json' },
    body: body && JSON.stringify(body),
  })
  const json = await res.json()
  if (!res.ok) throw new Error(`${method} ${path}: ${JSON.stringify(json)}`)
  return json.value
}

let session
try {
  for (let i = 0; ; i++) {
    try {
      session = await call('POST', '/session', { capabilities: { alwaysMatch: { browserName: 'safari' } } })
      break
    } catch (e) {
      if (i > 20) throw e
      await new Promise((ok) => setTimeout(ok, 500))
    }
  }
  const id = session.sessionId
  await call('POST', `/session/${id}/url`, { url })
  // Safari can answer before the page is ready; a few tries, then the error itself is the result.
  let result
  for (let i = 0; ; i++) {
    try {
      result = await call('POST', `/session/${id}/execute/sync`, { script: `return (${probe})()`, args: [] })
      break
    } catch (e) {
      if (i >= 4) {
        result = { error: String(e.message), invert: {}, svgUrl: {} }
        break
      }
      await new Promise((ok) => setTimeout(ok, 1000))
    }
  }
  const same = (a, b) => !!b && a?.length === b.length && a.every((v, i) => Math.abs(v - b[i]) <= 2)
  const works = (r) => ({ drawImage: same(r.pixel, r.want), fill: same(r.fillPixel, r.want) })
  result.works = { invert: works(result.invert), svgUrl: works(result.svgUrl) }
  const text = JSON.stringify(result, null, 2)
  console.log(text)
  await mkdir('target/webkit-check', { recursive: true })
  await writeFile('target/webkit-check/safari-filter.json', text)
  await call('DELETE', `/session/${id}`)
} finally {
  driver.kill()
  server.close()
}
