// node tools/rawcurve-test.mts
import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'
import {
  addPoint,
  CURVE_IDS,
  curveParams,
  curvesFrom,
  curveTable,
  isLinear,
  LINEAR,
  linearCurves,
  MAX_POINTS,
  movePoint,
  parametricFor,
  parametricTable,
  parametricZone,
  removePoint,
  type CurvePoints,
} from '../src/tools/editor/core/rawcurve.ts'

// The core modules import each other without the extension.
registerHooks({
  resolve: (specifier, context, next) => next(context.parentURL?.includes('/src/tools/editor/core/') && /^\.\/[^.]+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
})
const { RAW_SECTIONS, rawDefaults, rawEffectiveCurves, rawHex, rawInt, rawIsIdentity, rawKnobVisible, rawOffMask, rawOffSet } = await import('../src/tools/editor/core/cameraraw.ts')

const near = (a: number, b: number, tolerance = 1e-4) => assert.ok(Math.abs(a - b) <= tolerance, `${a} should be within ${tolerance} of ${b}`)

// ---- the drawn curve -------------------------------------------------------
{
  const t = curveTable(LINEAR)
  assert.equal(t.length, 256)
  for (let i = 0; i < 256; i++) near(t[i]!, i / 255)
}
{
  // Through every one of its points, smoothly: no step bigger than the slope allows.
  const points: CurvePoints = [[0, 0], [64, 32], [192, 220], [255, 255]]
  const t = curveTable(points)
  for (const [x, y] of points) near(t[x]! * 255, y, 1e-3)
  for (let i = 1; i < 256; i++) assert.ok(Math.abs(t[i]! - t[i - 1]!) * 255 < 4, `a step at ${i}`)
}
{
  // Flat beyond moved end points; a straight line between two of them.
  const t = curveTable([[50, 10], [200, 240]])
  near(t[0]! * 255, 10, 1e-3)
  near(t[49]! * 255, 10, 1e-3)
  near(t[125]! * 255, 125, 1e-3)
  near(t[255]! * 255, 240, 1e-3)
}
{
  // The spline of a wild curve overshoots; the table never leaves the range.
  const t = curveTable([[0, 255], [3, 0], [6, 255], [250, 0], [255, 255]])
  for (const v of t) assert.ok(v >= 0 && v <= 1 && Number.isFinite(v))
}
{
  // An inverted picture.
  const t = curveTable([[0, 255], [255, 0]])
  near(t[0]!, 1)
  near(t[255]!, 0)
}

// ---- touching it -----------------------------------------------------------
{
  const a = addPoint(LINEAR, 128.4, 140.6)
  assert.deepEqual(a.points, [[0, 0], [128, 141], [255, 255]])
  assert.equal(a.index, 1)
  // A press right beside a point takes that point.
  const b = addPoint(a.points, 129, 20)
  assert.equal(b.points, a.points)
  assert.equal(b.index, 1)
  assert.deepEqual(LINEAR, [[0, 0], [255, 255]], 'the shared line is never changed')
}
{
  let points: CurvePoints = LINEAR
  for (let x = 10; points.length < MAX_POINTS; x += 12) points = addPoint(points, x, x).points
  const full = addPoint(points, 250, 250)
  assert.equal(full.points, points)
  assert.equal(full.index, -1)
}
{
  const p: CurvePoints = [[0, 0], [100, 100], [200, 200], [255, 255]]
  assert.deepEqual(movePoint(p, 1, 120, 90)[1], [120, 90])
  const right = movePoint(p, 1, 250, 400)[1]!
  assert.ok(right[0] < 200 && right[0] >= 196 && right[1] === 255, 'stops short of its neighbour')
  const left = movePoint(p, 2, 10, -50)[2]!
  assert.ok(left[0] > 100 && left[0] <= 104 && left[1] === 0)
  assert.deepEqual(movePoint(p, 0, -20, 30)[0], [0, 30])
  assert.deepEqual(movePoint(p, 3, 300, 220)[3], [255, 220])
  assert.deepEqual(movePoint(p, 0, 40, 0)[0], [40, 0], 'an end point slides in')
  assert.deepEqual(p[1], [100, 100])
}
{
  const p: CurvePoints = [[0, 0], [100, 120], [255, 255]]
  assert.deepEqual(removePoint(p, 1), [[0, 0], [255, 255]])
  assert.equal(removePoint(p, 0), p, 'the ends stay')
  assert.equal(removePoint(p, 2), p)
  assert.equal(removePoint(p, 9), p)
}
assert.ok(isLinear(LINEAR))
assert.ok(isLinear([[0, 0], [90, 90], [255, 255]]))
assert.ok(!isLinear([[0, 0], [90, 91], [255, 255]]))
assert.ok(!isLinear([[10, 10], [255, 255]]), 'flat below 10')

// ---- saved with the layer --------------------------------------------------
{
  const curves = { ...linearCurves(), rgb: [[0, 0], [64, 40], [255, 250]] as CurvePoints, blue: [[0, 30], [255, 255]] as CurvePoints }
  const params = curveParams(curves)
  assert.ok(Object.values(params).every((v) => typeof v === 'string'))
  assert.deepEqual(curvesFrom(JSON.parse(JSON.stringify(params))), curves)
  assert.deepEqual(curveParams(linearCurves()), {}, 'an untouched curve adds nothing to the file')
  assert.deepEqual(curvesFrom({}), linearCurves())
  for (const bad of ['', 'abc', '0,0', '0,0 10', '200,0 100,50', '0,0 0,10 255,255', '0,0 300,10', '0,0 NaN,4 255,255', 5, null, Array.from({ length: 40 }, (_, i) => `${i * 5},${i}`).join(' ')])
    for (const id of CURVE_IDS) assert.deepEqual(curvesFrom({ [Object.keys(curveParams({ ...linearCurves(), [id]: [[0, 9], [255, 255]] }))[0]!]: bad })[id], LINEAR, `${String(bad)} in ${id}`)
}

// ---- the parametric curve --------------------------------------------------
const none = { curveHi: 0, curveLights: 0, curveDarks: 0, curveSh: 0 }
{
  const t = parametricTable(none)
  for (let i = 0; i < 256; i++) near(t[i]!, i / 255)
}
{
  // The numbers layers saved before 3.3.7 were developed with.
  const y = 160 / 255
  const pin = Math.min(1, 8 * y * (1 - y))
  const b = (c: number) => Math.exp(-(((y - c) / 0.17) ** 2))
  near(parametricTable({ ...none, curveLights: 100 })[160]!, y + pin * 0.22 * b(0.625))
  near(parametricTable({ curveHi: -50, curveLights: 20, curveDarks: 70, curveSh: 10 })[160]!, y + pin * 0.22 * (-0.5 * b(0.875) + 0.2 * b(0.625) + 0.7 * b(0.375) + 0.1 * b(0.125)))
  const t = parametricTable({ ...none, curveSh: 100, curveHi: 100 })
  near(t[0]!, 0)
  near(t[255]!, 1)
}
assert.deepEqual([0, 0.24, 0.26, 0.6, 0.76, 1].map(parametricZone), ['curveSh', 'curveSh', 'curveDarks', 'curveLights', 'curveHi', 'curveHi'])
{
  // Dragged to a place it can reach, the curve goes through it.
  const v = parametricFor(none, 'curveDarks', 100 / 255, 0.48)
  near(parametricTable({ ...none, curveDarks: v })[100]!, 0.48, 0.002)
  assert.equal(parametricFor(none, 'curveDarks', 100 / 255, 5), 100)
  assert.equal(parametricFor(none, 'curveDarks', 100 / 255, -5), -100)
  for (const x of [0, 1]) assert.ok(Number.isFinite(parametricFor(none, x ? 'curveHi' : 'curveSh', x, 0.5)))
}

// ---- in Camera Raw ---------------------------------------------------------
{
  // Saved layers keep their switched-off sections as bits in this order.
  assert.deepEqual(RAW_SECTIONS.map((s) => s.id), ['light', 'curve', 'color', 'mixer', 'grading', 'effects', 'detail', 'halftone'])
  assert.ok(!rawOffSet(0b1111111).has('halftone'))
  assert.equal(rawOffMask(new Set(['halftone'])), 128)
}
{
  const v = rawDefaults()
  assert.ok(rawIsIdentity(v, linearCurves()))
  assert.ok(!rawIsIdentity(v, { ...linearCurves(), red: [[0, 0], [100, 120], [255, 255]] }))
  assert.ok(rawIsIdentity(v, { ...linearCurves(), red: [[0, 0], [100, 100], [255, 255]] }))
  assert.ok(!rawIsIdentity({ ...v, halftone: 40 }, linearCurves()))
  assert.ok(rawIsIdentity({ ...v, htSize: 30, htPaper: 0, htColors: 2 }, linearCurves()), 'its settings alone do nothing')
  const bent = { ...linearCurves(), rgb: [[0, 40], [255, 255]] as CurvePoints }
  assert.deepEqual(rawEffectiveCurves(bent, new Set(['curve'])), linearCurves())
  assert.equal(rawEffectiveCurves(bent, new Set(['light'])), bent)
}
{
  // What the halftone section shows.
  const shown = (v: Record<string, number>): string[] =>
    RAW_SECTIONS.find((s) => s.id === 'halftone')!.knobs.filter((k) => rawKnobVisible(k, { ...rawDefaults(), ...v })).map((k) => k.key)
  assert.deepEqual(shown({}), ['halftone'])
  assert.deepEqual(shown({ halftone: 50 }), ['halftone', 'htShape', 'htColors', 'htPaper', 'htSize', 'htAngle', 'htDensity', 'htSoft'])
  assert.ok(shown({ halftone: 50, htColors: 2 }).includes('htInk'))
  assert.ok(!shown({ halftone: 50, htShape: 4 }).includes('htAngle'), 'turning rings changes nothing')
}
{
  // Every choice and colour has a default the panel can show.
  for (const k of RAW_SECTIONS.flatMap((s) => s.knobs)) {
    assert.ok(k.value >= k.min && k.value <= k.max, k.key)
    if (k.options) assert.equal(k.max, k.options.length - 1)
  }
}
assert.equal(rawHex(0xff8000), '#ff8000')
assert.equal(rawHex(0), '#000000')
assert.equal(rawInt('#ff8000'), 0xff8000)
assert.equal(rawInt('nonsense'), 0)

console.log('rawcurve: ok')
