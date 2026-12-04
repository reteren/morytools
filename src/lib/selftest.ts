// The WebView's half of the self-test (Settings → About, src-tauri/src/selftest.rs):
// what Rust cannot see from outside — the engine, Canvas 2D readback, the
// canvas filter, WebGL2 and the Editor's WebGL paths that stand in for the
// filter on WebKit (D-115), and the Editor's own checks (selftest-editor.ts).
// Each probe reports its own error.

type Probe = Record<string, unknown>

function probe(fn: () => Probe): Probe {
  try {
    return fn()
  } catch (e) {
    return { error: String(e) }
  }
}

/** One 4 x 4 canvas of a single colour. */
function swatch(rgba: string): HTMLCanvasElement {
  const c = document.createElement('canvas')
  c.width = 4
  c.height = 4
  const g = c.getContext('2d')!
  g.fillStyle = rgba
  g.fillRect(0, 0, 4, 4)
  return c
}

function pixel(c: HTMLCanvasElement): number[] {
  return [...c.getContext('2d', { willReadFrequently: true })!.getImageData(1, 1, 1, 1).data]
}

export async function frontendProbe(): Promise<Probe> {
  const { canvasFilterWorks } = await import('../tools/editor/core/canvasfilter')
  const { colorSpaceInto, gradientMapInto } = await import('../tools/editor/core/gpufilters')
  const { editorProbe } = await import('./selftest-editor')
  let editor: Probe
  try {
    editor = { ...(await editorProbe()) }
  } catch (e) {
    editor = { passed: false, error: String(e) }
  }
  return {
    userAgent: navigator.userAgent,
    devicePixelRatio: window.devicePixelRatio,
    screen: [screen.width, screen.height],
    readback: probe(() => ({ rgba: pixel(swatch('rgb(200, 50, 10)')) })),
    canvasFilter: probe(() => ({ works: canvasFilterWorks(), property: 'filter' in CanvasRenderingContext2D.prototype })),
    webgl2: probe(() => {
      const gl = document.createElement('canvas').getContext('webgl2')
      if (!gl) return { available: false }
      return { available: true, version: gl.getParameter(gl.VERSION), maxTexture: gl.getParameter(gl.MAX_TEXTURE_SIZE), floatTargets: !!gl.getExtension('EXT_color_buffer_float') }
    }),
    // Identity tables and matrix: the colour must come back as it went in.
    colorSpace: probe(() => {
      const c = swatch('rgba(200, 50, 10, 0.5)')
      const table = Array.from({ length: 256 }, (_, i) => i)
      const ran = colorSpaceInto(c, c, [table, table, table], [1, 0, 0, 0, 1, 0, 0, 0, 1])
      return { ran, rgba: pixel(c), expect: [200, 50, 10, 128] }
    }),
    // A black-to-white map: each channel becomes the luma (BT.601) of 200, 50, 10.
    gradientMap: probe(() => {
      const c = swatch('rgb(200, 50, 10)')
      const lut = new Uint8ClampedArray(1024)
      for (let i = 0; i < 256; i++) lut.set([i, i, i, 255], i * 4)
      const ran = gradientMapInto(c, c, lut)
      return { ran, rgba: pixel(c), expect: [90, 90, 90, 255] }
    }),
    // The Editor itself: GPU vs Rust, PSD and project round trips, and the
    // looks compared with Windows (selftest-editor.ts).
    editor,
  }
}
