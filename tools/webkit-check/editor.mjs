import { EditorDoc, Layer, ctx2d, newCanvas } from '../../src/tools/editor/core/doc.svelte.ts'
import { toSrgb } from '../../src/tools/editor/core/colorspace.ts'
import { composite } from '../../src/tools/editor/core/composite.ts'
import { Renderer } from '../../src/tools/editor/core/render.ts'
import { filterInto } from '../../src/tools/editor/core/gpufilters.ts'
import { adjustInto } from '../../src/tools/editor/core/adjust.ts'
import { rawAvailable, rawDevelopInto, rawRelease } from '../../src/tools/editor/core/cameraraw.ts'
import { DEFAULT_BRUSH, Stroke } from '../../src/tools/editor/core/brush.ts'
import { mapText, renderText, textLayer } from '../../src/tools/editor/core/text.ts'
import { GRADIENT_PRESETS } from '../../src/tools/editor/core/gradient.ts'
import { identity } from '../../src/tools/editor/core/transform.ts'

const width = 128
const height = 96

function source() {
  const c = newCanvas(width, height)
  const g = ctx2d(c)
  const src = g.createImageData(width, height)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const i = (y * width + x) * 4
      src.data[i] = 30 + x * 1.5
      src.data[i + 1] = 30 + y * 2
      src.data[i + 2] = ((x >> 3) ^ (y >> 3)) & 1 ? 224 : 44
      src.data[i + 3] = x > 48 && x < 80 && y > 18 && y < 34 ? 128 : 255
    }
  }
  g.putImageData(src, 0, 0)
  return c
}

function webglProbe() {
  const gl = newCanvas(8, 8).getContext('webgl2')
  if (!gl) return { available: false }
  const debug = gl.getExtension('WEBGL_debug_renderer_info')
  const info = { available: true, version: gl.getParameter(gl.VERSION), renderer: gl.getParameter(gl.RENDERER),
    unmaskedRenderer: debug ? gl.getParameter(debug.UNMASKED_RENDERER_WEBGL) : null,
    maxTexture: gl.getParameter(gl.MAX_TEXTURE_SIZE),
    colorBufferFloat: !!gl.getExtension('EXT_color_buffer_float'), extensions: gl.getSupportedExtensions() }
  gl.clearColor(0.25, 0.5, 0.75, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  const bytes = new Uint8Array(4)
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  info.clearRead = { rgba: [...bytes], error: gl.getError() }
  const fb = gl.createFramebuffer()
  gl.bindFramebuffer(gl.FRAMEBUFFER, fb)
  const buffer = gl.createRenderbuffer()
  gl.bindRenderbuffer(gl.RENDERBUFFER, buffer)
  gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA16F, 8, 8)
  gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, buffer)
  const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER)
  gl.clearBufferfv(gl.COLOR, 0, new Float32Array([0.25, 0.5, 1.5, 1]))
  const floats = new Float32Array(4)
  gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.FLOAT, floats)
  info.floatRead = { complete: status === gl.FRAMEBUFFER_COMPLETE, status, rgba: [...floats], error: gl.getError() }
  gl.deleteRenderbuffer(buffer)
  gl.deleteFramebuffer(fb)
  return info
}

export async function runEditorProbes() {
  document.body.style.cssText = 'background:#272727;color:#fff;font:14px Arial;display:grid;grid-template-columns:repeat(5, 1fr);align-content:start;gap:12px'
  const cases = {}
  function check(name, draw) {
    const tile = document.createElement('div')
    const title = document.createElement('div')
    title.textContent = name
    tile.append(title)
    document.body.append(tile)
    try {
      const { canvas, ...details } = draw()
      if (canvas) {
        const { width, height } = canvas
        cases[name] = { ...details, width, height, png: canvas.toDataURL('image/png'),
          rgba: Array.from(ctx2d(canvas).getImageData(0, 0, width, height).data) }
        const preview = newCanvas(width, height)
        preview.style.background = 'repeating-conic-gradient(#909090 0% 25%, #b0b0b0 0% 50%) 0 0 / 12px 12px'
        ctx2d(preview).drawImage(canvas, 0, 0)
        tile.append(preview)
      } else {
        cases[name] = details
        tile.append('Unavailable')
      }
    } catch (error) {
      cases[name] = { error: error.stack ?? String(error) }
      tile.append(String(error))
    }
  }
  const src = source()
  const raster = new Layer('Fixture', width, height)
  raster.ctx.drawImage(src, 0, 0)
  const canvasFilterProperty = 'filter' in ctx2d(newCanvas(1, 1))
  const table = Array.from({ length: 256 }, (_, i) => i)
  const profile = { name: 'Synthetic non-sRGB', icc: [], tables: [table.map((x) => Math.round(x * 0.55)), table, table],
    matrix: [1, 0, 0, 0, 0, 1, 0, 1, 0] }
  const colors = { light: '#e0e0e0', dark: '#acacac' }
  const webgl = webglProbe()
  check('input', () => ({ canvas: src }))
  check('css-filter', () => {
    const canvas = newCanvas(width, height)
    const g = ctx2d(canvas)
    g.filter = 'invert(1)'
    g.drawImage(src, 0, 0)
    return { canvas, filterValue: g.filter }
  })
  check('colorspace', () => ({ canvas: toSrgb(src, profile) }))
  check('gradient-map', () => {
    const layer = Layer.gradientMap('Sunset', width, height, { gradient: GRADIENT_PRESETS.find((item) => item.id === 'sunset').gradient,
      style: 'linear', params: { angle: 0, scale: 1, reverse: false } })
    return { canvas: composite([raster, layer], width, height) }
  })
  for (const colored of [false, true]) {
    check(colored ? 'renderer-profile' : 'renderer-control', () => {
      const canvas = newCanvas(width, height)
      canvas.style.cssText = `width:${width}px;height:${height}px;position:absolute`
      document.body.append(canvas)
      try {
        const doc = new EditorDoc('Fixture', width, height)
        doc.layers = [raster]
        if (colored) doc.color = profile
        new Renderer(canvas).draw(doc, { zoom: 1, panX: 0, panY: 0 }, () => null, colors)
        return { canvas }
      } finally {
        canvas.remove()
      }
    })
  }
  for (const [name, fn, filter] of [
    ['gaussian-blur', filterInto, { kind: 'gaussianBlur', radius: 5 }],
    ['sharpen', filterInto, { kind: 'sharpen', amount: 2, radius: 3 }],
    ['seeded-noise', filterInto, { kind: 'addNoise', amount: 0.35, seed: 42, mono: true }],
    ['adjust-invert', adjustInto, { kind: 'invert' }],
    ['adjust-hue', adjustInto, { kind: 'hueSaturation', hue: 45, saturation: 0.25, lightness: -0.10 }],
    ['adjust-brightness', adjustInto, { kind: 'brightnessContrast', brightness: 0.24, contrast: 0.35 }],
    ['adjust-threshold', adjustInto, { kind: 'threshold', level: 128 }],
  ]) {
    check(name, () => {
      const output = newCanvas(width, height)
      const ok = fn(output, src, filter)
      return { ok, canvas: ok ? output : null }
    })
  }
  for (const [name, params] of [
    ['camera-raw-basic', { exposure: 0.8, contrast: 24, saturation: -20 }],
    ['camera-raw-detail', { texture: 35, clarity: 50, dehaze: 35, exposure: -0.25 }],
  ]) {
    check(name, () => {
      const canvas = newCanvas(width, height)
      return { rawAvailable: rawAvailable(), ok: rawDevelopInto(canvas, src, params, 'fixture'), canvas }
    })
  }
  rawRelease()

  const clip = newCanvas(width, height)
  ctx2d(clip).fillRect(12, 12, 100, 72)
  for (const kind of ['brush', 'pencil', 'eraser']) {
    check(kind, () => {
      const layer = new Layer(kind, width, height)
      if (kind === 'eraser') layer.ctx.drawImage(src, 0, 0)
      const stroke = new Stroke(kind, layer, { ...DEFAULT_BRUSH, hardness: 0.4, flow: 0.6, opacity: 0.8 },
        [230, 80, 35], width, height)
      stroke.to({ x: 7, y: 16, pressure: 0.35 })
      stroke.to({ x: 56.5, y: 43.25, pressure: 0.8 })
      stroke.to({ x: 118, y: 65, pressure: 1 })
      stroke.apply(layer.ctx, 0, 0, clip)
      return { canvas: layer.canvas, dirty: stroke.dirty() }
    })
  }
  await document.fonts.ready
  const text = { value: 'Mory 42\nПривет', font: 'Arial', size: 21, align: 'center', color: [236, 191, 100] }
  check('text', () => ({ canvas: renderText(text) }))
  check('text-transformed', () => {
    const placement = { a: 0.9, b: 0.36, c: -0.24, d: 0.9, e: 48, f: 14 }
    const layer = mapText(textLayer('Fixture', text, identity()), placement)
    const canvas = newCanvas(width, height)
    ctx2d(canvas).drawImage(layer.canvas, layer.x, layer.y)
    return { canvas, placement: [layer.x, layer.y, layer.canvas.width, layer.canvas.height] }
  })
  return { cases, webgl, canvasFilterProperty, userAgent: navigator.userAgent }
}
