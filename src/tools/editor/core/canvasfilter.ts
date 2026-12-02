// Whether a Canvas 2D `filter` is really applied. Chromium (WebView2) applies
// it; Safari / WKWebView (the Mac build) has no `filter` on the context at all
// (macOS 15, Safari 27), and Playwright's WebKit has the property but draws
// unfiltered. So the answer is measured, once: one pixel drawn through
// invert(1) and read back. Where it does not work, the colour profile and
// gradient maps run as WebGL shaders instead (gpufilters.ts).

let works: boolean | undefined

export function canvasFilterWorks(): boolean {
  if (works !== undefined) return works
  works = false
  try {
    const src = document.createElement('canvas')
    src.width = 1
    src.height = 1
    const s = src.getContext('2d')
    const out = document.createElement('canvas')
    out.width = 1
    out.height = 1
    const g = out.getContext('2d', { willReadFrequently: true })
    if (!s || !g || !('filter' in g)) return works
    s.fillStyle = 'rgb(200, 50, 10)'
    s.fillRect(0, 0, 1, 1)
    g.filter = 'invert(1)'
    g.drawImage(src, 0, 0)
    const d = g.getImageData(0, 0, 1, 1).data
    works = Math.abs(d[0]! - 55) < 6 && Math.abs(d[1]! - 205) < 6 && Math.abs(d[2]! - 245) < 6
  } catch {
    works = false
  }
  return works
}
