// The Editor's part of the window self-test (docs/MACOS.md, stage 5): what the
// Editor does in this WebView, measured against Rust and against the same run
// on Windows. Pictures are made in code; nothing of the user's is read.
//
// - filter <kind>: every GPU filter (gpufilters.ts, adjust.ts) beside its Rust
//   twin (editor/filters.rs) on one picture: the shader maths must stay the
//   Rust maths here as well as it does in WebView2.
// - psd / psb / project: a document with blend modes, masks, a fill, a
//   gradient map, an adjustment, a text, a layer style, a group (and in a
//   project a smart object and a filter layer) is saved, opened again with the
//   Editor's own code (core/layerio.svelte.ts) and must look the same.
// - camera raw, text, styles, blends, colour profile, brush: no Rust twin, so
//   each is compared, as a small thumbnail, with what WebView2 drew on Windows
//   (selftest-editor-ref.json, written by `node tools/selftest-editor-ref.mjs`).
//
// Each check reports its own numbers; a missing reference is reported, not failed.

import * as ipc from './ipc'
import reference from './selftest-editor-ref.json'
import { DEFAULT_BRUSH, Stroke } from '../tools/editor/core/brush'
import { canvasFilterWorks } from '../tools/editor/core/canvasfilter'
import { rawAvailable, rawDefaults, rawDevelopInto, rawRelease } from '../tools/editor/core/cameraraw'
import { glitchDefaults, glitchPreset } from '../tools/editor/core/glitchery'
import { GLITCHERY, glitchInto } from '../tools/editor/core/glitchgpu'
import { toSrgb } from '../tools/editor/core/colorspace'
import { compositeComplete } from '../tools/editor/core/composite'
import { BLENDS, ctx2d, EditorDoc, Layer, newCanvas } from '../tools/editor/core/doc.svelte'
import { buildFilter, FILTERS } from '../tools/editor/core/filters'
import { ensureFont } from '../tools/editor/core/fontload'
import { filterInto } from '../tools/editor/core/gpufilters'
import { GRADIENT_PRESETS } from '../tools/editor/core/gradient'
import { loadLayers, runEffect, runnersOf, stageCanvas, stageLayers } from '../tools/editor/core/layerio.svelte'
import { emptyStyle, factoryEffect, type EffectKind, type LayerStyle } from '../tools/editor/core/layerstyle'
import { boxQuad, makeContents, placedLayer } from '../tools/editor/core/smart'
import { renderText, textLayer } from '../tools/editor/core/text'
import type { TextData } from '../tools/editor/core/textplace'
import { identity } from '../tools/editor/core/transform'

export interface EditorCheck {
  name: string
  ok: boolean
  ms: number
  detail: string
  /** Numbers the check measured (differences, positions). */
  stats?: Record<string, number>
  /** The result as a THUMB_W x THUMB_H RGBA thumbnail, base64: the reference of the next run. */
  thumb?: string
}

interface Reference {
  thumb?: string
  stats?: Record<string, number>
}

const REFS = reference as Record<string, Reference>

const W = 192
const H = 144
const THUMB_W = 24
const THUMB_H = 18

/** The test picture: two ramps, a checker in blue and a half-transparent block. */
function source(): HTMLCanvasElement {
  const c = newCanvas(W, H)
  const g = ctx2d(c)
  const img = g.createImageData(W, H)
  for (let y = 0; y < H; y++) {
    for (let x = 0; x < W; x++) {
      const i = (y * W + x) * 4
      img.data[i] = 20 + x
      img.data[i + 1] = 20 + y * 1.5
      img.data[i + 2] = ((x >> 3) ^ (y >> 3)) & 1 ? 224 : 44
      img.data[i + 3] = x > 72 && x < 120 && y > 28 && y < 52 ? 128 : 255
    }
  }
  g.putImageData(img, 0, 0)
  return c
}

function pixels(c: HTMLCanvasElement): Uint8ClampedArray {
  return (c.getContext('2d', { willReadFrequently: true }) ?? ctx2d(c)).getImageData(0, 0, c.width, c.height).data
}

/** Per pixel the largest channel difference; then its mean, 99th percentile and maximum. */
function difference(a: Uint8ClampedArray, b: Uint8ClampedArray): { mean: number; p99: number; max: number } {
  if (a.length !== b.length) return { mean: 255, p99: 255, max: 255 }
  const n = a.length / 4
  const per = new Uint16Array(256)
  let sum = 0
  for (let i = 0; i < a.length; i += 4) {
    let d = 0
    for (let k = 0; k < 4; k++) d = Math.max(d, Math.abs(a[i + k]! - b[i + k]!))
    per[d]!++
    sum += d
  }
  let max = 0
  let p99 = 0
  let seen = 0
  for (let d = 0; d < 256; d++) {
    if (per[d]! === 0) continue
    max = d
    seen += per[d]!
    if (p99 === 0 && seen >= n * 0.99) p99 = d
  }
  return { mean: round(sum / n), p99, max }
}

const round = (v: number) => Math.round(v * 100) / 100

/** The picture boxed down to THUMB_W x THUMB_H, colour premultiplied by alpha. */
function thumbnail(c: HTMLCanvasElement): Uint8Array {
  const px = pixels(c)
  const out = new Uint8Array(THUMB_W * THUMB_H * 4)
  for (let ty = 0; ty < THUMB_H; ty++) {
    for (let tx = 0; tx < THUMB_W; tx++) {
      const x0 = Math.floor((tx * c.width) / THUMB_W)
      const x1 = Math.max(x0 + 1, Math.floor(((tx + 1) * c.width) / THUMB_W))
      const y0 = Math.floor((ty * c.height) / THUMB_H)
      const y1 = Math.max(y0 + 1, Math.floor(((ty + 1) * c.height) / THUMB_H))
      let r = 0, g = 0, b = 0, a = 0, n = 0
      for (let y = y0; y < y1; y++) {
        for (let x = x0; x < x1; x++) {
          const i = (y * c.width + x) * 4
          const al = px[i + 3]!
          r += px[i]! * al
          g += px[i + 1]! * al
          b += px[i + 2]! * al
          a += al
          n++
        }
      }
      // Premultiplied: a cell that is almost transparent stays almost black
      // instead of showing the colour of its few faint pixels at full strength.
      const o = (ty * THUMB_W + tx) * 4
      out.set([r / (255 * n), g / (255 * n), b / (255 * n), a / n], o)
    }
  }
  return out
}

const toBase64 = (bytes: Uint8Array) => btoa(String.fromCharCode(...bytes))
const fromBase64 = (s: string) => Uint8ClampedArray.from(atob(s), (ch) => ch.charCodeAt(0))

/** Ink of a text picture: its weighted centre and height, in pixels. */
function ink(c: HTMLCanvasElement): { cx: number; cy: number; top: number; bottom: number } {
  const px = pixels(c)
  let sx = 0, sy = 0, sa = 0, top = c.height, bottom = -1
  for (let y = 0; y < c.height; y++) {
    for (let x = 0; x < c.width; x++) {
      const a = px[(y * c.width + x) * 4 + 3]!
      if (a === 0) continue
      sx += x * a
      sy += y * a
      sa += a
      if (a > 64) {
        top = Math.min(top, y)
        bottom = Math.max(bottom, y)
      }
    }
  }
  return sa > 0 ? { cx: round(sx / sa), cy: round(sy / sa), top, bottom } : { cx: -1, cy: -1, top: -1, bottom: -1 }
}

class Run {
  checks: EditorCheck[] = []

  async check(name: string, fn: () => Promise<Omit<EditorCheck, 'name' | 'ms'>> | Omit<EditorCheck, 'name' | 'ms'>): Promise<void> {
    const start = performance.now()
    let c: Omit<EditorCheck, 'name' | 'ms'>
    try {
      c = await fn()
    } catch (e) {
      c = { ok: false, detail: `error: ${e instanceof Error ? e.message : String(e)}` }
    }
    this.checks.push({ name, ms: Math.round(performance.now() - start), ...c })
  }
}

/**
 * `picture` against the Windows thumbnail of `name`. `mean` and `max`: how far
 * the thumbnails may differ (fonts and GPUs round differently).
 */
function againstWindows(name: string, picture: HTMLCanvasElement, mean = 3, max = 40, extra = ''): Omit<EditorCheck, 'name' | 'ms'> {
  const thumb = thumbnail(picture)
  const ref = REFS[name]?.thumb
  const prefix = extra ? `${extra}; ` : ''
  if (!ref) return { ok: true, detail: `${prefix}no Windows reference yet`, thumb: toBase64(thumb) }
  const d = difference(Uint8ClampedArray.from(thumb), fromBase64(ref))
  const ok = d.mean <= mean && d.max <= max
  return { ok, detail: `${prefix}thumbnail vs Windows: mean ${d.mean}, max ${d.max} (allowed ${mean}, ${max})`, stats: { thumbMean: d.mean, thumbMax: d.max }, thumb: toBase64(thumb) }
}

/** GPU against Rust: no worse than on Windows by more than a little. */
function gpuVsRust(name: string, gpu: Uint8ClampedArray, rust: Uint8ClampedArray): Omit<EditorCheck, 'name' | 'ms'> {
  const d = difference(gpu, rust)
  const ref = REFS[name]?.stats
  const stats = { mean: d.mean, p99: d.p99, max: d.max }
  if (!ref) return { ok: true, detail: `GPU vs Rust: mean ${d.mean}, p99 ${d.p99}, max ${d.max}; no Windows reference yet`, stats }
  const ok = d.mean <= (ref.mean ?? 0) + 1.5 && d.p99 <= (ref.p99 ?? 0) + 8
  return { ok, detail: `GPU vs Rust: mean ${d.mean}, p99 ${d.p99}, max ${d.max}; Windows ${ref.mean}, ${ref.p99}, ${ref.max}`, stats }
}

const SHAPE_EFFECTS: EffectKind[] = ['dropShadow', 'stroke', 'outerGlow', 'bevelEmboss', 'innerShadow']

function styleWith(kinds: EffectKind[]): LayerStyle {
  return { ...emptyStyle(), effects: kinds.map((k) => factoryEffect(k)) }
}

/** A rounded shape on its own layer, for styles. */
function shapeLayer(name: string, x: number, y: number, w: number, h: number, color: string): Layer {
  const l = new Layer(name, w, h, x, y)
  l.ctx.fillStyle = color
  l.ctx.beginPath()
  l.ctx.roundRect(0, 0, w, h, Math.min(w, h) / 4)
  l.ctx.fill()
  return l
}

const TEXT: TextData = { value: 'Mory 42\nПривет', font: 'Arial', size: 26, align: 'center', color: [236, 191, 100] }

/**
 * The document saved and opened again: what PSD holds (D-093: styles baked,
 * texts as pixels), plus for a project a smart object and a filter layer.
 */
function testDocument(src: HTMLCanvasElement, project: boolean): EditorDoc {
  const d = new EditorDoc('self-test', W, H)
  const base = new Layer('Base', W, H)
  base.ctx.drawImage(src, 0, 0)

  const multiply = new Layer('Multiply', W, H)
  const mg = multiply.ctx.createLinearGradient(0, 0, W, H)
  mg.addColorStop(0, '#ff8040')
  mg.addColorStop(1, '#4080ff')
  multiply.ctx.fillStyle = mg
  multiply.ctx.fillRect(0, 0, W, H)
  multiply.blend = 'multiply'
  multiply.opacity = 0.7
  multiply.mask = newCanvas(W, H)
  const mask = ctx2d(multiply.mask)
  const mm = mask.createLinearGradient(0, 0, 0, H)
  mm.addColorStop(0, '#000')
  mm.addColorStop(1, '#fff')
  mask.fillStyle = mm
  mask.fillRect(0, 0, W, H)

  const fill = Layer.fill('Fill', W, H, '#3060c0')
  fill.blend = 'screen'
  fill.opacity = 0.4

  const map = Layer.gradientMap('Map', W, H, { gradient: GRADIENT_PRESETS.find((p) => p.id === 'sunset')!.gradient, style: 'linear', params: { angle: 0, scale: 1, reverse: false } })
  map.opacity = 0.5

  const hue = new Layer('Hue', W, H)
  hue.kind = 'modifier'
  hue.filterKind = 'hueSaturation'
  hue.filterParams = { hue: 30, saturation: 0.2, lightness: 0 }

  const group = Layer.group('Group')
  const inGroup = shapeLayer('In group', 12, 90, 70, 40, '#20c070')
  inGroup.blend = 'overlay'
  group.children = [inGroup]

  const styled = shapeLayer('Styled', 110, 70, 60, 50, '#c04080')
  styled.style = styleWith(['dropShadow', 'stroke'])

  const text = textLayer('Text', TEXT, { ...identity(), e: 20, f: 8 })

  d.layers = [base, multiply, fill, map, hue, group, styled, text]
  if (project) {
    const inner = new Layer('Inner', 64, 48)
    inner.ctx.fillStyle = '#f0f0f0'
    inner.ctx.fillRect(0, 0, 64, 48)
    inner.ctx.fillStyle = '#d02020'
    inner.ctx.fillRect(8, 8, 48, 32)
    const contents = makeContents([inner], 64, 48, inner.canvas)
    const quad = boxQuad(64, 48, 8, 8).map((p, i) => ({ x: p.x + (i >= 2 ? 10 : 0), y: p.y })) as ReturnType<typeof boxQuad>
    const smart = placedLayer(new Layer('Smart', 1, 1), contents, quad)
    const blur = new Layer('Blur', W, H)
    blur.kind = 'effect'
    blur.filterKind = 'gaussianBlur'
    blur.filterParams = { radius: 2 }
    blur.mask = newCanvas(W, H)
    ctx2d(blur.mask).fillStyle = '#fff'
    ctx2d(blur.mask).fillRect(0, 0, W / 2, H)
    d.layers.push(smart, blur)
  }
  return d
}

/** Kind, blend and children of every layer, to see a round trip kept the tree. */
function treeOf(layers: Layer[]): string {
  return layers.map((l) => `${l.kind}:${l.blend}${l.mask ? '+mask' : ''}${l.style ? '+style' : ''}${l.children.length ? `(${treeOf(l.children)})` : ''}`).join(' ')
}

async function roundTrip(run: Run, src: HTMLCanvasElement, ext: 'psd' | 'psb' | 'mtproj'): Promise<void> {
  const label = ext === 'mtproj' ? 'project' : ext
  await run.check(`${label} round trip`, async () => {
    const doc = testDocument(src, ext === 'mtproj')
    const before = await compositeComplete(doc.layers, W, H, runnersOf(doc))
    const merged = await stageCanvas(before, 'self-test-merged')
    const dest = merged.replace(/[^\\/]+$/, `morytools-self-test.${ext}`)
    let after: Layer[]
    let notes = ''
    if (ext === 'mtproj') {
      const staged = await stageLayers(doc)
      await ipc.editorSaveProject(dest, staged.manifest, staged.files, staged.masks)
      const opened = await ipc.editorOpenProject(dest)
      after = await loadLayers(opened.manifest, opened.layers)
    } else {
      const staged = await stageLayers(doc, true)
      const id = ipc.newJobId('self-test')
      const saved = await ipc.editorSavePsd(id, dest, staged.manifest, staged.files, staged.masks, merged)
      const opened = await ipc.editorOpenPsd(ipc.newJobId('self-test'), dest)
      after = await loadLayers(opened.manifest, opened.layers)
      const n = opened.notes
      notes = `skipped on save ${saved.skipped}, composite used ${n.usedComposite}, effects baked ${n.effectsBaked}, groups flattened ${n.flattenedGroups}, unsupported [${n.unsupported.join(', ')}]`
      if (n.usedComposite) return { ok: false, detail: `the ${ext} opened as one flat picture; ${notes}` }
    }
    const again = await compositeComplete(after, W, H, runnersOf(doc))
    const d = difference(pixels(before), pixels(again))
    const ref = REFS[`${label} round trip`]?.stats
    const close = ref ? d.mean <= (ref.mean ?? 0) + 1 && d.p99 <= (ref.p99 ?? 0) + 6 : d.p99 <= 8
    const tree = treeOf(after)
    const expected = ext === 'mtproj' ? treeOf(doc.layers) : null
    const sameTree = expected === null || tree === expected
    const textKept = ext !== 'mtproj' || after.some((l) => l.kind === 'text' && l.text?.data.value === TEXT.value)
    const smartKept = ext !== 'mtproj' || after.some((l) => l.kind === 'smart' && l.smart?.contents.width === 64)
    const parts = [
      `reopened vs saved: mean ${d.mean}, p99 ${d.p99}, max ${d.max}${ref ? `; Windows ${ref.mean}, ${ref.p99}` : ''}`,
      `layers ${tree}`,
      sameTree ? '' : `expected ${expected}`,
      textKept ? '' : 'the text layer lost its words',
      smartKept ? '' : 'the smart object lost its contents',
      notes,
    ].filter(Boolean)
    const look = againstWindows(`${label} picture`, before, 3, 48)
    return { ok: close && sameTree && textKept && smartKept && look.ok, detail: `${parts.join('; ')}; picture: ${look.detail}`, stats: { mean: d.mean, p99: d.p99, max: d.max }, thumb: look.thumb }
  })
}

export async function editorProbe(): Promise<{ passed: boolean; checks: EditorCheck[] }> {
  const run = new Run()
  const src = source()
  const srcPixels = pixels(src)

  // Every GPU filter beside Rust, with the knobs a filter opens with.
  for (const def of FILTERS) {
    const values: Record<string, number | boolean> = { seed: 42 }
    const filter = buildFilter(def, values, { primary: [20, 20, 20], secondary: [240, 240, 240] })
    await run.check(`filter ${def.kind}`, async () => {
      const gpu = newCanvas(W, H)
      if (!filterInto(gpu, src, filter)) return { ok: true, detail: 'not on the GPU here: Rust does it (the fallback)' }
      const rust = await ipc.editorFilterRaw(ipc.newJobId('self-test'), new ImageData(new Uint8ClampedArray(srcPixels), W, H), filter)
      return gpuVsRust(`filter ${def.kind}`, pixels(gpu), rust)
    })
  }

  await run.check('camera raw identity', () => {
    const out = newCanvas(W, H)
    if (!rawDevelopInto(out, src, { ...rawDefaults() }, 'self-test')) return { ok: !rawAvailable(), detail: `did not run (WebGL2 for Camera Raw: ${rawAvailable()})` }
    const d = difference(pixels(out), srcPixels)
    return { ok: d.p99 <= 2, detail: `defaults change the picture by mean ${d.mean}, p99 ${d.p99}, max ${d.max}`, stats: d }
  })
  for (const [name, params] of [
    ['camera raw basic', { exposure: 0.8, contrast: 24, saturation: -20, temperature: 15 }],
    ['camera raw detail', { texture: 35, clarity: 50, dehaze: 35, exposure: -0.25 }],
  ] as const) {
    await run.check(name, () => {
      const out = newCanvas(W, H)
      if (!rawDevelopInto(out, src, { ...rawDefaults(), ...params }, 'self-test')) return { ok: !rawAvailable(), detail: 'did not run' }
      return againstWindows(name, out)
    })
  }
  rawRelease()

  // Glitchery: no reference picture, but what must hold on any machine.
  await run.check('glitchery', () => {
    if (!GLITCHERY.available()) return { ok: true, detail: 'no WebGL2 with float targets: the menu item says so' }
    const glitch = (params: Record<string, number>): Uint8ClampedArray => {
      const out = newCanvas(W, H)
      glitchInto(out, src, params)
      return pixels(out)
    }
    const still = difference(glitch(glitchDefaults()), srcPixels)
    // Through the codec with the finest table: there and back.
    const codec = difference(glitch({ ...glitchDefaults(), acGain: 1.01 }), srcPixels)
    const broken = glitch(glitchPreset('meltdown', 7))
    const again = difference(broken, glitch(glitchPreset('meltdown', 7)))
    const damage = difference(broken, srcPixels)
    return {
      ok: still.max === 0 && codec.p99 <= 6 && again.max === 0 && damage.mean > 5,
      detail: `untouched max ${still.max}; codec there and back p99 ${codec.p99}; same seed max ${again.max}; damage mean ${damage.mean}`,
      stats: codec,
    }
  })

  await run.check('colour profile', () => {
    const table = Array.from({ length: 256 }, (_, i) => i)
    const profile = { name: 'Self-test', icc: [], tables: [table.map((x) => Math.round(x * 0.55)), table, table], matrix: [1, 0, 0, 0, 0, 1, 0, 1, 0] }
    return againstWindows('colour profile', toSrgb(src, profile), 3, 40, `canvas filter ${canvasFilterWorks() ? 'works' : 'missing, WebGL path'}`)
  })

  await run.check('gradient map', async () => {
    const base = new Layer('Base', W, H)
    base.ctx.drawImage(src, 0, 0)
    const map = Layer.gradientMap('Sunset', W, H, { gradient: GRADIENT_PRESETS.find((p) => p.id === 'sunset')!.gradient, style: 'linear', params: { angle: 0, scale: 1, reverse: false } })
    return againstWindows('gradient map', await compositeComplete([base, map], W, H, runnersOf(null)))
  })

  await run.check('blend modes', async () => {
    // One column per mode: a colour ramp over the test picture.
    const cw = 8
    const bw = BLENDS.length * cw
    const base = new Layer('Base', bw, H)
    base.ctx.drawImage(src, 0, 0, bw, H)
    const layers = [base]
    BLENDS.forEach((blend, i) => {
      const l = new Layer(blend, cw, H, i * cw, 0)
      const g = l.ctx.createLinearGradient(0, 0, 0, H)
      g.addColorStop(0, 'rgba(255, 64, 32, 1)')
      g.addColorStop(0.5, 'rgba(32, 200, 255, 0.8)')
      g.addColorStop(1, 'rgba(250, 250, 250, 0.6)')
      l.ctx.fillStyle = g
      l.ctx.fillRect(0, 0, cw, H)
      l.blend = blend
      layers.push(l)
    })
    return againstWindows('blend modes', await compositeComplete(layers, bw, H, runnersOf(null)), 3, 40, `${BLENDS.length} modes`)
  })

  await run.check('layer styles', async () => {
    const base = new Layer('Base', W, H)
    base.ctx.drawImage(src, 0, 0)
    const shape = shapeLayer('Shape', 40, 30, 110, 80, '#40a0e0')
    shape.style = styleWith(SHAPE_EFFECTS)
    return againstWindows('layer styles', await compositeComplete([base, shape], W, H, runnersOf(null)), 3, 48, SHAPE_EFFECTS.join(', '))
  })

  await run.check('fonts', async () => {
    const fonts = await ipc.editorFonts()
    const family = fonts.includes('Arial') ? 'Arial' : (fonts.find((f) => /helvetica/i.test(f)) ?? fonts[0] ?? '')
    const file = family ? await ipc.editorFontFile(family) : null
    const loaded = family ? await ensureFont(family) : false
    return { ok: fonts.length > 0 && file !== null && loaded, detail: `${fonts.length} families; ${family || 'none'}: file ${file ? 'found' : 'missing'}, ${loaded ? 'loads' : 'does not load'}`, stats: { families: fonts.length } }
  })

  await run.check('text', async () => {
    await ensureFont(TEXT.font)
    await document.fonts.ready
    const c = renderText(TEXT)
    const i = ink(c)
    const ref = REFS.text?.stats
    // The 3 px lower text of WebKit (docs/MACOS.md, stage 1): the ink's centre against Windows.
    const dy = ref ? round(i.cy - (ref.cy ?? 0)) : 0
    const dx = ref ? round(i.cx - (ref.cx ?? 0)) : 0
    const placed = Math.abs(dy) <= 1.5 && Math.abs(dx) <= 3
    // macOS draws the same font heavier and smoother (mean 14 on the first Mac
    // run): the thumbnail only has to show the same words; where they sit is `placed`.
    const look = againstWindows('text', c, 24, 200, `box ${c.width}x${c.height}, ink centre ${i.cx}, ${i.cy}${ref ? ` (Windows ${ref.cx}, ${ref.cy}: dx ${dx}, dy ${dy})` : ''}, ink rows ${i.top}-${i.bottom}`)
    return { ...look, ok: look.ok && placed && i.cy >= 0, stats: { ...look.stats, cx: i.cx, cy: i.cy, top: i.top, bottom: i.bottom, width: c.width, height: c.height } }
  })

  await run.check('brush', () => {
    const layer = new Layer('Brush', W, H)
    const clip = newCanvas(W, H)
    ctx2d(clip).fillRect(12, 12, W - 24, H - 24)
    const stroke = new Stroke('brush', layer, { ...DEFAULT_BRUSH, hardness: 0.4, flow: 0.6, opacity: 0.8 }, [230, 80, 35], W, H)
    stroke.to({ x: 7, y: 20, pressure: 0.35 })
    stroke.to({ x: 90.5, y: 70.25, pressure: 0.8 })
    stroke.to({ x: 180, y: 110, pressure: 1 })
    stroke.apply(layer.ctx, 0, 0, clip)
    return againstWindows('brush', layer.canvas)
  })

  await run.check('effect layer fallback', async () => {
    // A filter that runs in Rust only through the effect runner (what the GPU cannot take).
    const out = await runEffect(src, { kind: 'gaussianBlur', radius: 3 } as Parameters<typeof runEffect>[1])
    const d = difference(pixels(out), srcPixels)
    return { ok: out.width === W && d.mean > 0.5, detail: `Rust blur through IPC changed the picture by mean ${d.mean}` }
  })

  for (const ext of ['psd', 'psb', 'mtproj'] as const) await roundTrip(run, src, ext)

  return { passed: run.checks.every((c) => c.ok), checks: run.checks }
}
