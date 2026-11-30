import assert from 'node:assert/strict'
import { performance } from 'node:perf_hooks'
import { registerHooks } from 'node:module'
import {
  createMask,
  cloneMask,
  isEmpty,
  maskBounds,
  combine,
  invertMask,
  selectAll,
  rectMask,
  ellipseMask,
  polygonMask,
  magicWand,
  featherMask,
  growMask,
  shrinkMask,
  maskToGray,
} from '../src/tools/editor/core/mask.ts'
import type { Mask, Pixels, Rect } from '../src/tools/editor/core/mask.ts'
import { maskOutline } from '../src/tools/editor/core/outline.ts'
import {
  identity,
  multiply,
  invert,
  apply,
  fromBox,
  corners,
  handlePoints,
  hitHandle,
  resizeCursor,
  drag,
  transformedBounds,
  distanceToBox,
} from '../src/tools/editor/core/transform.ts'
import type { TransformState } from '../src/tools/editor/core/transform.ts'
import {
  blurDab,
  sharpenDab,
  createSmudge,
  smudgeDab,
  cloneDab,
  dodgeDab,
  burnDab,
  spongeDab,
} from '../src/tools/editor/core/retouch.ts'

// Production uses bundler resolution. Resolve only this core's extensionless relative
// imports for Node's native type stripping without changing the application tsconfig.
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (context.parentURL?.includes('/src/tools/editor/core/') && /^\.\.?\/[^.]+$/.test(specifier)) {
      return nextResolve(`${specifier}.ts`, context)
    }
    return nextResolve(specifier, context)
  },
})
const { floodFill, gradientFill } = await import('../src/tools/editor/core/fill.ts')
const { docAffine, placedBounds, relativeTo, sameAffine, insideText, linearCss, barShift, textParams, readTextPlacement } = await import(
  '../src/tools/editor/core/textplace.ts'
)

function area(m: Mask): number {
  return m.data.reduce((sum, v) => sum + v, 0) / 255
}
function near(actual: number, expected: number, tolerance = 1): void {
  assert.ok(Math.abs(actual - expected) <= tolerance, `${actual} should be within ${tolerance} of ${expected}`)
}
function pixels(width: number, height: number, color: [number, number, number, number] = [0, 0, 0, 255]): Pixels {
  const data = new Uint8ClampedArray(width * height * 4)
  for (let p = 0; p < data.length; p += 4) data.set(color, p)
  return { width, height, data }
}
const hard = { tolerance: 0, contiguous: true, antialias: false }
const square = rectMask(100, 100, { x: 20, y: 30, width: 40, height: 40 })
assert.equal(area(square), 1600)
assert.deepEqual(maskBounds(square), { x: 20, y: 30, width: 40, height: 40 })
near(area(rectMask(100, 100, { x: 20.2, y: 30.4, width: 40.3, height: 20.5 }, true)), 40.3 * 20.5, 0.2)
near(area(ellipseMask(200, 150, { x: 25.2, y: 15.4, width: 140, height: 100 })), Math.PI * 70 * 50, 2)
near(
  area(
    polygonMask(100, 100, [
      { x: 10, y: 10 },
      { x: 90, y: 10 },
      { x: 50, y: 90 },
    ]),
  ),
  3200,
  1,
)
near(
  area(
    polygonMask(100, 100, [
      { x: 10, y: 10 },
      { x: 90, y: 90 },
      { x: 10, y: 90 },
      { x: 90, y: 10 },
    ]),
  ),
  3200,
  1,
)
assert.ok(isEmpty(ellipseMask(10, 10, { x: -100, y: 0, width: 10, height: 10 }, false)))
assert.ok(
  isEmpty(
    polygonMask(
      10,
      10,
      [
        { x: -20, y: 0 },
        { x: -10, y: 10 },
        { x: -30, y: 10 },
      ],
      false,
    ),
  ),
)
assert.deepEqual(invertMask(invertMask(square)), square)
const gray = createMask(3, 1)
gray.data.set([0, 128, 255])
assert.deepEqual(invertMask(invertMask(gray)), gray)
assert.deepEqual(maskToGray(gray), new Uint8ClampedArray([0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255]))
assert.deepEqual(combine(gray, gray, 'add'), gray)
assert.deepEqual(combine(gray, gray, 'intersect'), gray)
assert.ok(isEmpty(combine(gray, gray, 'subtract')))
assert.ok(isEmpty(combine(null, gray, 'intersect')))
assert.equal(area(selectAll(10, 20)), 200)
assert.deepEqual(shrinkMask(growMask(square, 7), 7), square)
assert.notEqual(cloneMask(square).data, square.data)
assert.throws(() => createMask(-1, 3), RangeError)
assert.throws(() => combine(createMask(1, 1), square, 'add'), RangeError)

const two = pixels(9, 5, [220, 10, 20, 255])
for (let y = 0; y < 5; y++) for (let x = 3; x < 6; x++) two.data.set([10, 20, 220, 255], (y * 9 + x) * 4)
assert.equal(area(magicWand(two, 0, 0, hard)), 15)
assert.equal(area(magicWand(two, 0, 0, { ...hard, contiguous: false })), 30)
assert.ok(isEmpty(magicWand(two, -1, 0, hard)))
assert.ok(isEmpty(magicWand(two, NaN, 0, hard)))
// Anti-aliasing as measured on Photoshop (ae2e569): the region stays fully
// selected, only the pixel just outside it is softened, by how far past the
// tolerance its colour is. Red against blue is 410 levels apart, past the
// 216-level fringe: nothing to soften.
const aa = magicWand(two, 0, 0, { ...hard, antialias: true })
assert.equal(aa.data[2], 255)
assert.equal(aa.data[3], 0)
assert.equal(aa.data[4], 0)
// 100 levels past the tolerance: the touching pixel gets (1 - 100 / 216) of it, the next one nothing.
const fringe = pixels(5, 1, [200, 100, 100, 255])
fringe.data.set([200, 100, 200, 255], 2 * 4)
fringe.data.set([200, 100, 200, 255], 3 * 4)
fringe.data.set([200, 100, 200, 255], 4 * 4)
const soft = magicWand(fringe, 0, 0, { ...hard, antialias: true })
assert.deepEqual([...soft.data], [255, 255, Math.round((1 - 100 / 216) * 255), 0, 0])
const diagonal = pixels(2, 2)
diagonal.data.set([255, 255, 255, 255], 0)
diagonal.data.set([255, 255, 255, 255], 12)
assert.equal(area(magicWand(diagonal, 0, 0, hard)), 1)
// A transparent seed takes every fully transparent pixel, whatever colour it
// hides (ae2e569: a copied selection leaves colour under zero alpha); a partly
// transparent one only within the tolerance.
const transparent = pixels(3, 1, [0, 0, 0, 0])
transparent.data[4] = 100
transparent.data[11] = 100
assert.equal(area(magicWand(transparent, 0, 0, hard)), 2)
assert.equal(area(magicWand(transparent, 0, 0, { ...hard, tolerance: 100 })), 3)

const loops = maskOutline(square)
assert.equal(loops.length, 1)
assert.equal(loops[0]!.length, 10)
assert.deepEqual(Array.from(loops[0]!), [20, 30, 60, 30, 60, 70, 20, 70, 20, 30])
const ring = combine(selectAll(5, 5), rectMask(5, 5, { x: 1, y: 1, width: 3, height: 3 }), 'subtract')
const ringLoops = maskOutline(ring)
assert.equal(ringLoops.length, 2)
assert.ok(ringLoops.every((loop) => loop.length === 10))
const twoCorners = createMask(2, 2)
twoCorners.data.set([255, 0, 0, 255])
assert.equal(maskOutline(twoCorners).length, 2)
assert.equal(maskOutline(createMask(0, 0)).length, 0)
assert.equal(maskOutline(gray).length, 1)

const filled = { ...two, data: two.data.slice() }
assert.deepEqual(floodFill(filled, 0, 0, [0, 255, 0, 255], { ...hard, opacity: 1 }), {
  x: 0,
  y: 0,
  width: 3,
  height: 5,
})
assert.equal(floodFill(filled, 0, 0, [0, 255, 0, 255], { ...hard, opacity: 1 }), null)
assert.equal(floodFill(filled, 0, 0, [255, 0, 0, 255], { ...hard, opacity: 0 }), null)
const clipped = pixels(4, 4, [0, 0, 0, 0])
const selection = rectMask(4, 4, { x: 1, y: 1, width: 2, height: 2 })
selection.data[5] = 128
assert.deepEqual(floodFill(clipped, 0, 0, [255, 0, 0, 128], { ...hard, opacity: 0.5, selection }), {
  x: 1,
  y: 1,
  width: 2,
  height: 2,
})
assert.deepEqual(Array.from(clipped.data.slice(20, 24)), [255, 0, 0, 32])
assert.equal(clipped.data[0], 0)
const gradient = pixels(3, 1, [0, 0, 0, 0])
const stops = [
  { offset: 1, color: [255, 255, 255, 255] as [number, number, number, number] },
  { offset: 0, color: [0, 0, 0, 255] as [number, number, number, number] },
]
assert.deepEqual(
  gradientFill(gradient, { x: 0.5, y: 0.5 }, { x: 2.5, y: 0.5 }, stops, { type: 'linear', opacity: 1 }),
  { x: 0, y: 0, width: 3, height: 1 },
)
assert.deepEqual(Array.from(gradient.data), [0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255])
assert.equal(stops[0]!.offset, 1)
gradientFill(gradient, { x: 0.5, y: 0.5 }, { x: 2.5, y: 0.5 }, stops, { type: 'radial', opacity: 1, reverse: true })
assert.equal(gradient.data[0], 255)
assert.equal(gradient.data[8], 0)
assert.deepEqual(
  gradientFill(gradient, { x: 0, y: 0 }, { x: 1, y: 0 }, stops, {
    type: 'linear',
    opacity: 1,
    selection: createMask(3, 1),
  }),
  { x: 0, y: 0, width: 0, height: 0 },
)

// Compare flood connectivity and morphology against independent small-image oracles.
let seed = 42
function random(): number {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
  return seed / 2 ** 32
}
for (let trial = 0; trial < 30; trial++) {
  const w = 7,
    h = 6,
    img = pixels(w, h),
    m = createMask(w, h)
  for (let i = 0; i < w * h; i++) {
    img.data[i * 4] = random() < 0.55 ? 0 : 255
    m.data[i] = random() * 255
  }
  const expected = createMask(w, h),
    pending = [0]
  expected.data[0] = 255
  while (pending.length) {
    const i = pending.pop()!,
      x = i % w,
      y = Math.floor(i / w)
    for (const [xx, yy] of [
      [x - 1, y],
      [x + 1, y],
      [x, y - 1],
      [x, y + 1],
    ]) {
      if (xx! < 0 || xx! >= w || yy! < 0 || yy! >= h) continue
      const n = yy! * w + xx!
      if (expected.data[n] === 0 && img.data[n * 4] === img.data[0]) {
        expected.data[n] = 255
        pending.push(n)
      }
    }
  }
  assert.deepEqual(magicWand(img, 0, 0, hard), expected)
  for (const grow of [true, false]) {
    const expected = createMask(w, h),
      r = trial % 8
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        let v = grow ? 0 : 255
        for (let yy = y - r; yy <= y + r; yy++)
          for (let xx = x - r; xx <= x + r; xx++) {
            const sample = xx < 0 || yy < 0 || xx >= w || yy >= h ? 0 : m.data[yy * w + xx]!
            v = grow ? Math.max(v, sample) : Math.min(v, sample)
          }
        expected.data[y * w + x] = v
      }
    assert.deepEqual(grow ? growMask(m, r) : shrinkMask(m, r), expected)
  }
  const binary = magicWand(img, 0, 0, { ...hard, contiguous: false })
  let perimeter = 0,
    contourLength = 0,
    signedArea = 0
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++)
      if (binary.data[y * w + x]) {
        for (const [xx, yy] of [
          [x - 1, y],
          [x + 1, y],
          [x, y - 1],
          [x, y + 1],
        ]) {
          if (xx! < 0 || yy! < 0 || xx! >= w || yy! >= h || !binary.data[yy! * w + xx!]) perimeter++
        }
      }
  for (const loop of maskOutline(binary)) {
    assert.equal(loop[0], loop[loop.length - 2])
    assert.equal(loop[1], loop[loop.length - 1])
    for (let p = 2; p < loop.length; p += 2) {
      contourLength += Math.abs(loop[p]! - loop[p - 2]!) + Math.abs(loop[p + 1]! - loop[p - 1]!)
      signedArea += (loop[p - 2]! * loop[p + 1]! - loop[p]! * loop[p - 1]!) / 2
    }
  }
  assert.equal(contourLength, perimeter)
  assert.equal(signedArea, area(binary))
}
assert.deepEqual(featherMask(square, 0), square)
assert.ok(isEmpty(featherMask(createMask(10, 10), 20)))
const feather = featherMask(square, 5)
near(area(feather), area(square), 2)
assert.ok(feather.data[50 * 100 + 19]! > 0 && feather.data[50 * 100 + 20]! < 255)
// Direct separable-box oracle catches sliding-window errors at narrow canvas edges.
for (const [w, h] of [
  [1, 1],
  [1, 9],
  [9, 1],
  [7, 6],
]) {
  for (const radius of [0.3, 1, 2, 20]) {
    const m = createMask(w!, h!)
    for (let i = 0; i < m.data.length; i++) m.data[i] = random() * 255
    const sigma = Math.min(radius, Math.max(w!, h!) * 2)
    let lower = Math.floor(Math.sqrt(4 * sigma * sigma + 1))
    if (lower % 2 === 0) lower--
    const count = Math.round((12 * sigma * sigma - 3 * lower * lower - 12 * lower - 9) / (-4 * lower - 4))
    let values = Float64Array.from(m.data)
    for (let pass = 0; pass < 3; pass++) {
      const r = ((pass < count ? lower : lower + 2) - 1) / 2
      for (const horizontal of [true, false]) {
        const result = new Float64Array(values.length)
        for (let y = 0; y < h!; y++)
          for (let x = 0; x < w!; x++) {
            let sum = 0
            for (let k = -r; k <= r; k++) {
              const xx = horizontal ? x + k : x,
                yy = horizontal ? y : y + k
              if (xx >= 0 && yy >= 0 && xx < w! && yy < h!) sum += values[yy * w! + xx]!
            }
            result[y * w! + x] = sum / (2 * r + 1)
          }
        values = result
      }
    }
    const actual = featherMask(m, radius).data,
      expected = new Uint8ClampedArray(values)
    for (let i = 0; i < actual.length; i++) near(actual[i]!, expected[i]!, 1)
  }
}
// Exhaust all 3x3 topologies, including holes and diagonal saddle contacts.
for (let bits = 0; bits < 512; bits++) {
  const m = createMask(3, 3)
  for (let i = 0; i < 9; i++) m.data[i] = bits & (1 << i) ? 255 : 0
  let signedArea = 0
  for (const loop of maskOutline(m)) {
    for (let p = 2; p < loop.length; p += 2) signedArea += (loop[p - 2]! * loop[p + 1]! - loop[p]! * loop[p - 1]!) / 2
    assert.equal(loop[0], loop[loop.length - 2])
    assert.equal(loop[1], loop[loop.length - 1])
  }
  assert.equal(signedArea, area(m))
}
// Transform math: pointer-down-relative drags, non-origin boxes and rotated local axes.
const original = fromBox({ x: 10, y: 20, width: 100, height: 50 })
const noMods = { shift: false, alt: false }
const scaled = drag(original, 'se', { x: 110, y: 70 }, { x: 210, y: 120 }, noMods)
assert.deepEqual(transformedBounds(scaled), { x: 10, y: 20, width: 200, height: 100 })
assert.deepEqual(original.m, identity())
const free = drag(original, 'se', { x: 110, y: 70 }, { x: 210, y: 70 }, { shift: true, alt: false })
assert.deepEqual(transformedBounds(free), { x: 10, y: 20, width: 200, height: 50 })
const centered = drag(original, 'se', { x: 110, y: 70 }, { x: 160, y: 95 }, { shift: false, alt: true })
assert.deepEqual(transformedBounds(centered), { x: -40, y: -5, width: 200, height: 100 })
assert.deepEqual(handlePoints(centered).move, handlePoints(original).move)
const edgeScaled = drag(original, 'e', { x: 110, y: 45 }, { x: 160, y: 100 }, noMods)
assert.deepEqual(transformedBounds(edgeScaled), { x: 10, y: 20, width: 150, height: 50 })
const moved = drag(original, 'move', { x: 0, y: 0 }, { x: 30, y: 20 }, { shift: true, alt: false })
assert.deepEqual(transformedBounds(moved), { x: 40, y: 20, width: 100, height: 50 })
const c = handlePoints(original).move
const angle = (22 * Math.PI) / 180
const rotated = drag(
  original,
  'rotate',
  { x: c.x + 100, y: c.y },
  { x: c.x + 100 * Math.cos(angle), y: c.y + 100 * Math.sin(angle) },
  { shift: true, alt: false },
)
near(Math.atan2(rotated.m.b, rotated.m.a), Math.PI / 12, 1e-12)
const rotatedCorner = corners(rotated)[2]
const rotatedScaled = drag(rotated, 'se', rotatedCorner, apply(rotated.m, { x: 210, y: 120 }), noMods)
near(Math.atan2(rotatedScaled.m.b, rotatedScaled.m.a), Math.PI / 12, 1e-12)
near(Math.hypot(rotatedScaled.m.a, rotatedScaled.m.b), 2, 1e-12)
const matrix = multiply({ a: 2, b: 1, c: -0.5, d: 3, e: 17, f: -8 }, rotated.m)
const inverse = invert(matrix)
assert.ok(inverse)
const product = multiply(matrix, inverse)
for (const key of ['a', 'b', 'c', 'd', 'e', 'f'] as const) near(product[key], identity()[key], 1e-12)
assert.equal(invert({ a: 0, b: 0, c: 0, d: 0, e: 0, f: 0 }), null)
assert.equal(hitHandle(rotated, handlePoints(rotated, 2).rotate, 2), 'rotate')
assert.equal(hitHandle(rotated, c, 2), 'move')
assert.equal(hitHandle(rotated, { x: -500, y: -500 }, 2), null)
// Ring round the box (author, 2026-11-11): 0 inside, the gap to the nearest edge outside.
{
  const plain = fromBox({ x: 10, y: 20, width: 100, height: 50 })
  assert.equal(distanceToBox(plain, { x: 50, y: 40 }), 0)
  near(distanceToBox(plain, { x: 130, y: 40 }), 20, 1e-12)
  near(distanceToBox(plain, { x: 113, y: 74 }), 5, 1e-12)
  assert.equal(distanceToBox(rotated, c), 0)
  assert.equal(distanceToBox(plain, { x: Number.NaN, y: 0 }), Infinity)
}
near(
  Math.hypot(
    handlePoints(rotated, 2).rotate.x - handlePoints(rotated, 2).n.x,
    handlePoints(rotated, 2).rotate.y - handlePoints(rotated, 2).n.y,
  ),
  12,
  1e-12,
)
const flipped = drag(original, 'e', { x: 110, y: 45 }, { x: -90, y: 45 }, noMods)
assert.deepEqual(transformedBounds(flipped), { x: -90, y: 20, width: 100, height: 50 })

// The cursor over a handle: a double arrow along the way that handle pulls.
{
  const all = (state: TransformState) => (['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'] as const).map((h) => resizeCursor(state, h).replace('-resize', '')).join(' ')
  const upright = 'nwse ns nesw ew nwse ns nesw ew'
  const turned = (box: Rect, degrees: number): TransformState => {
    const a = (degrees * Math.PI) / 180
    return { box, m: { a: Math.cos(a), b: Math.sin(a), c: -Math.sin(a), d: Math.cos(a), e: 0, f: 0 } }
  }
  const box = { x: 10, y: 20, width: 100, height: 50 }
  assert.equal(all(fromBox(box)), upright)
  // Corners stay diagonal on a long thin frame, and on one with no height at all.
  assert.equal(all(fromBox({ x: 0, y: 0, width: 2000, height: 4 })), upright)
  assert.equal(all(fromBox({ x: 0, y: 0, width: 2000, height: 0 })), upright)
  assert.equal(all(fromBox({ x: 5, y: 5, width: 0, height: 0 })), upright)
  // Turned with the frame, to the nearest of the four arrows.
  assert.equal(all(turned(box, 20)), upright)
  assert.equal(all(turned(box, 45)), 'ns nesw ew nwse ns nesw ew nwse')
  assert.equal(all(turned(box, 90)), 'nesw ew nwse ns nesw ew nwse ns')
  assert.equal(all(turned(box, -45)), 'ew nwse ns nesw ew nwse ns nesw')
  assert.equal(all(turned(box, 180)), upright)
  // Mirrored: the corner called nw is on the right now.
  assert.equal(all(flipped), 'nesw ns nwse ew nesw ns nwse ew')
  // Distorted: each corner by its own two edges, a side by the line to the one across.
  const quad: TransformState = { ...fromBox(box), quad: [{ x: 0, y: 0 }, { x: 100, y: 0 }, { x: 100, y: 100 }, { x: 0, y: 100 }] }
  assert.equal(all(quad), upright)
  const diamond: TransformState = { ...fromBox(box), quad: [{ x: 0, y: -50 }, { x: 50, y: 0 }, { x: 0, y: 50 }, { x: -50, y: 0 }] }
  assert.equal(all(diamond), 'ns nesw ew nwse ns nesw ew nwse')
}

// Retouch alpha, selection, kernel snapshots, carried color and tonal behavior.
function rgba(img: Pixels, x: number, y: number): number[] {
  return Array.from(img.data.slice((y * img.width + x) * 4, (y * img.width + x) * 4 + 4))
}
const impulse = pixels(7, 7, [0, 0, 0, 0])
impulse.data.set([255, 0, 0, 255], (3 * 7 + 3) * 4)
blurDab(impulse, 3.5, 3.5, 5, 1, 1)
assert.deepEqual(rgba(impulse, 3, 3), [255, 0, 0, 28])
assert.deepEqual(rgba(impulse, 2, 3), [255, 0, 0, 28])
assert.deepEqual(rgba(impulse, 0, 0), [0, 0, 0, 0])
const detail = pixels(7, 7, [100, 100, 100, 128])
detail.data.set([150, 150, 150, 128], (3 * 7 + 3) * 4)
sharpenDab(detail, 3.5, 3.5, 5, 1, 1)
assert.deepEqual(rgba(detail, 3, 3), [194, 194, 194, 128])
const source = pixels(2, 1, [0, 0, 0, 0])
source.data.set([255, 0, 0, 255], 0)
const clone = pixels(1, 1, [0, 0, 0, 0])
cloneDab(clone, source, 0.5, 0.5, 0.5, 0, 2, 1, 1)
assert.deepEqual(rgba(clone, 0, 0), [255, 0, 0, 128])
const aliased = pixels(6, 1)
for (let x = 0; x < 6; x++) aliased.data[x * 4] = x * 40
cloneDab(aliased, aliased, 3, 0.5, -1, 0, 6, 1, 1)
assert.deepEqual(
  [aliased.data[4], aliased.data[8], aliased.data[12], aliased.data[16], aliased.data[20]],
  [0, 40, 80, 120, 160],
)
const smear = pixels(9, 5, [0, 0, 255, 255])
for (let y = 0; y < 5; y++) for (let x = 0; x < 4; x++) smear.data.set([255, 0, 0, 255], (y * 9 + x) * 4)
const carried = createSmudge(smear, 2.5, 2.5, 3)
smudgeDab(carried, smear, 4.5, 2.5, 3, 1, 0.5)
assert.deepEqual(rgba(smear, 4, 2), [128, 0, 128, 255])
smudgeDab(carried, smear, 6.5, 2.5, 3, 1, 0.5)
assert.deepEqual(rgba(smear, 6, 2), [64, 0, 192, 255])
const grayTone = pixels(1, 1, [128, 128, 128, 100])
dodgeDab(grayTone, 0.5, 0.5, 2, 1, 0.5, 'midtones')
assert.ok(grayTone.data[0]! > 128)
assert.equal(grayTone.data[3], 100)
burnDab(grayTone, 0.5, 0.5, 2, 1, 1, 'midtones')
assert.ok(grayTone.data[0]! < 128)
assert.equal(grayTone.data[3], 100)
const blackTone = pixels(1, 1, [0, 0, 0, 255])
dodgeDab(blackTone, 0.5, 0.5, 2, 1, 0.5, 'midtones')
assert.equal(blackTone.data[0], 0)
dodgeDab(blackTone, 0.5, 0.5, 2, 1, 0.5, 'shadows')
assert.equal(blackTone.data[0], 128)
const whiteTone = pixels(1, 1, [255, 255, 255, 255])
burnDab(whiteTone, 0.5, 0.5, 2, 1, 0.5, 'highlights')
assert.equal(whiteTone.data[0], 128)
const sponge = pixels(1, 1, [180, 100, 60, 80])
spongeDab(sponge, 0.5, 0.5, 2, 1, 1, 'desaturate')
assert.deepEqual(rgba(sponge, 0, 0), [119, 119, 119, 80])
const colorful = pixels(1, 1, [150, 120, 100, 80])
spongeDab(colorful, 0.5, 0.5, 2, 1, 1, 'saturate')
assert.ok(colorful.data[0]! - colorful.data[2]! > 50)
assert.equal(colorful.data[3], 80)
const round = pixels(21, 21, [100, 100, 100, 255])
dodgeDab(round, 10.5, 10.5, 20, 0.5, 1, 'shadows')
assert.equal(round.data[(10 * 21 + 10) * 4], round.data[(10 * 21 + 14) * 4])
assert.ok(round.data[(10 * 21 + 17) * 4]! < round.data[(10 * 21 + 14) * 4]!)
assert.equal(round.data[(10 * 21 + 20) * 4], 100)
const onePixel = rectMask(9, 9, { x: 4, y: 4, width: 1, height: 1 })
const dabChecks: ((img: Pixels, sel: Mask) => { x: number; y: number; width: number; height: number })[] = [
  (img, sel) => blurDab(img, 4.5, 4.5, 6, 0.5, 1, sel),
  (img, sel) => sharpenDab(img, 4.5, 4.5, 6, 0.5, 1, sel),
  (img, sel) => smudgeDab(createSmudge(img, 1.5, 1.5, 6), img, 4.5, 4.5, 6, 0.5, 1, sel),
  (img, sel) => cloneDab(img, img, 4.5, 4.5, -3, -3, 6, 0.5, 1, sel),
  (img, sel) => dodgeDab(img, 4.5, 4.5, 6, 0.5, 1, 'midtones', sel),
  (img, sel) => burnDab(img, 4.5, 4.5, 6, 0.5, 1, 'midtones', sel),
  (img, sel) => spongeDab(img, 4.5, 4.5, 6, 0.5, 1, 'desaturate', sel),
]
for (const operation of dabChecks) {
  const img = pixels(9, 9, [70, 80, 90, 128])
  img.data.set([150, 120, 100, 128], (4 * 9 + 4) * 4)
  const before = img.data.slice(),
    dirty = operation(img, onePixel)
  assert.deepEqual(dirty, { x: 4, y: 4, width: 1, height: 1 })
  for (let p = 0; p < before.length; p++) if (Math.floor(p / 4) !== 40) assert.equal(img.data[p], before[p])
  const snapshot = img.data.slice()
  assert.deepEqual(operation(img, createMask(9, 9)), { x: 0, y: 0, width: 0, height: 0 })
  assert.deepEqual(img.data, snapshot)
}
// ---- text layers (D-105): placement by an affine, kept in the project ------------
{
  const data = { value: 'Hi\nthere', font: 'Arial', size: 32, color: [10, 20, 30] as [number, number, number], align: 'center' as const }
  const turned = { a: 0, b: 1, c: -1, d: 0, e: 5, f: 7 }
  const p = { data, m: turned }
  // The placement is relative to the layer: the document map adds its x, y.
  assert.deepEqual(docAffine(p, 100, 200), { a: 0, b: 1, c: -1, d: 0, e: 105, f: 207 })
  assert.deepEqual(relativeTo(docAffine(p, 100, 200), 100, 200), turned)
  // Bounds: whole pixels round the turned box, corners a hair off an integer snap to it.
  assert.deepEqual(placedBounds({ a: 1, b: 0, c: 0, d: 1, e: 10, f: 20 }, 50, 30), { x: 10, y: 20, width: 50, height: 30 })
  assert.deepEqual(placedBounds({ a: 1, b: 0, c: 0, d: 1, e: 10 + 1e-9, f: 20 - 1e-9 }, 50, 30), { x: 10, y: 20, width: 50, height: 30 })
  assert.deepEqual(placedBounds(turned, 50, 30), { x: -25, y: 7, width: 30, height: 50 })
  assert.deepEqual(placedBounds({ a: 2, b: 0, c: 0, d: 0.5, e: 0.5, f: 0 }, 10, 10), { x: 0, y: 0, width: 21, height: 5 })
  const r45 = Math.SQRT1_2
  const b45 = placedBounds({ a: r45, b: r45, c: -r45, d: r45, e: 0, f: 0 }, 100, 100)
  assert.deepEqual(b45, { x: -71, y: 0, width: 142, height: 142 })
  // Mirrored still has a box of positive size.
  assert.deepEqual(placedBounds({ a: -1, b: 0, c: 0, d: 1, e: 60, f: 0 }, 50, 30), { x: 10, y: 0, width: 50, height: 30 })
  assert.ok(sameAffine(turned, { ...turned, e: 5 + 1e-12 }))
  assert.ok(!sameAffine(turned, { ...turned, a: 0.001 }))
  // Hit test inside the turned box, not its bounds.
  const rot = { a: r45, b: r45, c: -r45, d: r45, e: 0, f: 0 }
  assert.ok(insideText(rot, 100, 100, { x: 0, y: 70 }))
  assert.ok(!insideText(rot, 100, 100, { x: -60, y: 10 }))
  assert.ok(!insideText({ a: 0, b: 0, c: 0, d: 0, e: 0, f: 0 }, 100, 100, { x: 0, y: 0 }))
  // The text box on screen: no CSS transform for a plain position, the linear part otherwise.
  assert.equal(linearCss({ a: 1, b: 0, c: 0, d: 1, e: 33, f: 44 }), 'none')
  assert.equal(linearCss(turned), 'matrix(0, 1, -1, 0, 0, 0)')
  // The options bar sits under the turned box: shifted from under the plain one.
  assert.deepEqual(barShift({ a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }, 80, 20), { x: 0, y: 0 })
  assert.deepEqual(barShift(turned, 80, 20), { x: -20, y: 60 })
  assert.deepEqual(barShift({ a: 2, b: 0, c: 0, d: 2, e: 0, f: 0 }, 80, 20), { x: 0, y: 20 })
  // Into the project and back.
  const params = textParams(p)
  assert.deepEqual(JSON.parse(JSON.stringify(params)), { text: { ...data, color: [10, 20, 30] }, textMatrix: [0, 1, -1, 0, 5, 7] })
  assert.deepEqual(readTextPlacement(JSON.parse(JSON.stringify(params))), p)
  // Anything off is not text (the layer then opens as its saved pixels).
  const bad = (change: (q: any) => void): void => {
    const q = JSON.parse(JSON.stringify(params))
    change(q)
    assert.equal(readTextPlacement(q), null, JSON.stringify(q))
  }
  bad((q) => delete q.text)
  bad((q) => (q.text.value = 5))
  bad((q) => (q.text.font = ''))
  bad((q) => (q.text.size = 0))
  bad((q) => (q.text.size = 'big'))
  bad((q) => (q.text.color = [1, 2]))
  bad((q) => (q.text.color = [1, 2, 300]))
  bad((q) => (q.text.align = 'justify'))
  bad((q) => (q.textMatrix = [1, 0, 0, 1, 0]))
  bad((q) => (q.textMatrix = [1, 0, 0, 1, 0, 'x']))
  bad((q) => (q.textMatrix = [1, 2, 2, 4, 0, 0]))
  assert.equal(readTextPlacement(null), null)
  assert.equal(readTextPlacement('text'), null)
}

console.log('Editor core correctness checks passed.')

function timed<T>(name: string, operation: () => T): T {
  const start = performance.now(),
    result = operation()
  console.log(`${name}: ${(performance.now() - start).toFixed(1)} ms`)
  return result
}
const large = pixels(4000, 4000)
const largeMask = timed('4000x4000 magic wand, contiguous, AA off', () => magicWand(large, 2000, 2000, hard))
assert.equal(largeMask.data[largeMask.data.length - 1], 255)
const blurred = timed('4000x4000 feather, radius 20', () => featherMask(largeMask, 20))
assert.equal(blurred.data[2000 * 4000 + 2000], 255)
assert.ok(blurred.data[0]! < 128)
timed('4000x4000 magic wand, contiguous, AA on', () => magicWand(large, 2000, 2000, { ...hard, antialias: true }))
const largeSquare = rectMask(4000, 4000, { x: 1000, y: 1000, width: 2000, height: 2000 })
const grown = timed('4000x4000 grow, radius 100', () => growMask(largeSquare, 100))
assert.deepEqual(
  timed('4000x4000 shrink, radius 100', () => shrinkMask(grown, 100)),
  largeSquare,
)
const largeLoops = timed('4000x4000 rectangle outline', () => maskOutline(largeSquare))
assert.equal(largeLoops.length, 1)
assert.equal(largeLoops[0]!.length, 10)

// Measure repeated size-200 dabs on a textured 16 MP image, with warm-up and fresh local pixels.
const retouchImage = pixels(4000, 4000)
const patch = new Uint8ClampedArray(420 * 220 * 4)
for (let y = 0; y < 220; y++)
  for (let x = 0; x < 420; x++) {
    const p = (y * 420 + x) * 4
    patch[p] = (x * 13 + y * 7) % 256
    patch[p + 1] = (x * 3 + y * 17) % 256
    patch[p + 2] = (x * 19 + y * 5) % 256
    patch[p + 3] = 100 + ((x * 7 + y * 9) % 156)
  }
function resetPatch(): void {
  for (let y = 0; y < 220; y++)
    retouchImage.data.set(patch.subarray(y * 420 * 4, (y + 1) * 420 * 4), ((1890 + y) * 4000 + 1890) * 4)
}
resetPatch()
let smearState = createSmudge(retouchImage, 2200, 2000, 200)
const benchmarks: [string, () => unknown][] = [
  ['blur', () => blurDab(retouchImage, 2000, 2000, 200, 0.5, 0.5)],
  ['sharpen', () => sharpenDab(retouchImage, 2000, 2000, 200, 0.5, 0.5)],
  ['smudge', () => smudgeDab(smearState, retouchImage, 2000, 2000, 200, 0.5, 0.5)],
  ['clone', () => cloneDab(retouchImage, retouchImage, 2000, 2000, 200, 0, 200, 0.5, 0.5)],
  ['dodge', () => dodgeDab(retouchImage, 2000, 2000, 200, 0.5, 0.5, 'midtones')],
  ['burn', () => burnDab(retouchImage, 2000, 2000, 200, 0.5, 0.5, 'midtones')],
  ['sponge', () => spongeDab(retouchImage, 2000, 2000, 200, 0.5, 0.5, 'saturate')],
]
for (const [name, operation] of benchmarks) {
  const durations: number[] = []
  for (let trial = 0; trial < 30; trial++) {
    resetPatch()
    if (name === 'smudge') smearState = createSmudge(retouchImage, 2200, 2000, 200)
    const start = performance.now()
    operation()
    const elapsed = performance.now() - start
    if (trial >= 10) durations.push(elapsed)
  }
  durations.sort((a, b) => a - b)
  console.log(
    `4000x4000 ${name} dab size 200: median ${durations[10]!.toFixed(2)} ms, p95 ${durations[18]!.toFixed(2)} ms`,
  )
}

resetPatch()
smearState = createSmudge(retouchImage, 2000, 2000, 200)
const smudgeStrokeStart = performance.now()
for (let x = 2001; x <= 2028; x++) smudgeDab(smearState, retouchImage, x, 2000, 200, 0.5, 0.5)
console.log(`4000x4000 smudge stroke 28 px, size 200, frequency 1: ${(performance.now() - smudgeStrokeStart).toFixed(2)} ms total`)

if (process.argv.includes('--large')) {
  const huge = pixels(8000, 8000)
  const selected = timed('8000x8000 magic wand, contiguous, AA off', () => magicWand(huge, 4000, 4000, hard))
  assert.equal(selected.data[selected.data.length - 1], 255)
  const feathered = timed('8000x8000 feather, radius 20', () => featherMask(selected, 20))
  assert.equal(feathered.data[4000 * 8000 + 4000], 255)
  const outlined = timed('8000x8000 full-canvas outline', () => maskOutline(selected))
  assert.equal(outlined.length, 1)
  assert.equal(outlined[0]!.length, 10)
}
