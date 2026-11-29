// The tone curves of Camera Raw: a parametric one (four zones, on the
// luminance) and point curves for the colour and for each channel. One table
// per curve feeds both the drawn line (RawCurve.svelte) and the shader
// (cameraraw.ts), so what is drawn is what the picture gets.

/** Input and output, 0..255. */
export type CurvePoint = readonly [number, number]
/** In input order; the first and the last one cannot be removed. */
export type CurvePoints = readonly CurvePoint[]

export const CURVE_IDS = ['rgb', 'red', 'green', 'blue'] as const
export type CurveId = (typeof CURVE_IDS)[number]
export type RawCurves = Readonly<Record<CurveId, CurvePoints>>

export const CURVE_ZONES = ['curveSh', 'curveDarks', 'curveLights', 'curveHi'] as const
export type CurveZone = (typeof CURVE_ZONES)[number]
/** What the panel shows: the four zones, or one of the point curves. */
export type CurveTab = 'zones' | CurveId
/** The four sliders, -100..100. */
export type ParametricValues = Readonly<Record<CurveZone, number>>

export const LINEAR: CurvePoints = [[0, 0], [255, 255]]
export const MAX_POINTS = 16
/** Two points are never closer than this along the input. */
const MIN_GAP = 4

const PARAM_KEYS: Record<CurveId, string> = { rgb: 'pointRgb', red: 'pointRed', green: 'pointGreen', blue: 'pointBlue' }

const clamp = (v: number, lo: number, hi: number): number => Math.max(lo, Math.min(hi, v))

export const linearCurves = (): RawCurves => ({ rgb: LINEAR, red: LINEAR, green: LINEAR, blue: LINEAR })

/** Whether the curve leaves every tone where it was. */
export function isLinear(points: CurvePoints): boolean {
  return points[0]![0] === 0 && points[points.length - 1]![0] === 255 && points.every(([x, y]) => x === y)
}

export const curvesLinear = (curves: RawCurves): boolean => CURVE_IDS.every((id) => isLinear(curves[id]))

/** The curve at every input step, 0..1: a natural cubic spline, flat beyond its ends. */
export function curveTable(points: CurvePoints): Float32Array {
  const n = points.length
  const x = points.map((p) => p[0])
  const y = points.map((p) => p[1])
  // Second derivatives at the points, from the usual tridiagonal system.
  const m = new Float64Array(n)
  const u = new Float64Array(n)
  for (let i = 1; i < n - 1; i++) {
    const h0 = x[i]! - x[i - 1]!
    const h1 = x[i + 1]! - x[i]!
    const s = h0 / (h0 + h1)
    const p = s * m[i - 1]! + 2
    m[i] = (s - 1) / p
    u[i] = ((6 * ((y[i + 1]! - y[i]!) / h1 - (y[i]! - y[i - 1]!) / h0)) / (h0 + h1) - s * u[i - 1]!) / p
  }
  m[n - 1] = 0
  for (let i = n - 2; i >= 0; i--) m[i] = m[i]! * m[i + 1]! + u[i]!

  const out = new Float32Array(256)
  let k = 0
  for (let i = 0; i < 256; i++) {
    let v: number
    if (i <= x[0]!) v = y[0]!
    else if (i >= x[n - 1]!) v = y[n - 1]!
    else {
      while (i > x[k + 1]!) k++
      const h = x[k + 1]! - x[k]!
      const a = (x[k + 1]! - i) / h
      const b = 1 - a
      v = a * y[k]! + b * y[k + 1]! + (((a * a * a - a) * m[k]! + (b * b * b - b) * m[k + 1]!) * h * h) / 6
    }
    out[i] = clamp(v / 255, 0, 1)
  }
  return out
}

/** A new point, or the one already there; index -1 when the curve is full. */
export function addPoint(points: CurvePoints, x: number, y: number): { points: CurvePoints; index: number } {
  const px = clamp(Math.round(x), 0, 255)
  const near = points.findIndex((p) => Math.abs(p[0] - px) < MIN_GAP)
  if (near >= 0) return { points, index: near }
  if (points.length >= MAX_POINTS) return { points, index: -1 }
  const at = points.findIndex((p) => p[0] > px)
  // Outside the ends of the curve there is nothing to bend.
  if (at <= 0) return { points, index: at === 0 ? 0 : points.length - 1 }
  const next = [...points]
  next.splice(at, 0, [px, clamp(Math.round(y), 0, 255)])
  return { points: next, index: at }
}

/** The point moved, kept between its neighbours. */
export function movePoint(points: CurvePoints, index: number, x: number, y: number): CurvePoints {
  const lo = index > 0 ? points[index - 1]![0] + MIN_GAP : 0
  const hi = index < points.length - 1 ? points[index + 1]![0] - MIN_GAP : 255
  return points.map((p, i) => (i === index ? [clamp(Math.round(x), lo, hi), clamp(Math.round(y), 0, 255)] : p))
}

export const removable = (points: CurvePoints, index: number): boolean => index > 0 && index < points.length - 1

export function removePoint(points: CurvePoints, index: number): CurvePoints {
  return removable(points, index) ? points.filter((_, i) => i !== index) : points
}

/** The touched curves as the layer's parameters ("x,y x,y …"). */
export function curveParams(curves: RawCurves): Record<string, string> {
  const line = LINEAR.join(' ')
  const out: Record<string, string> = {}
  for (const id of CURVE_IDS) {
    const text = curves[id].join(' ')
    if (text !== line) out[PARAM_KEYS[id]] = text
  }
  return out
}

/** The curves saved in a layer's parameters; anything broken is a straight line. */
export function curvesFrom(params: Record<string, unknown>): RawCurves {
  const read = (id: CurveId): CurvePoints => {
    const text = params[PARAM_KEYS[id]]
    if (typeof text !== 'string') return LINEAR
    const points = text.split(' ').map((p) => p.split(',').map(Number))
    const ok =
      points.length >= 2 &&
      points.length <= MAX_POINTS &&
      points.every((p, i) => p.length === 2 && p.every((v) => Number.isFinite(v) && v >= 0 && v <= 255) && (i === 0 || p[0]! > points[i - 1]![0]!))
    return ok ? points.map((p): CurvePoint => [p[0]!, p[1]!]) : LINEAR
  }
  return { rgb: read('rgb'), red: read('red'), green: read('green'), blue: read('blue') }
}

// ---- the parametric curve --------------------------------------------------

const ZONE_CENTER: Record<CurveZone, number> = { curveSh: 0.125, curveDarks: 0.375, curveLights: 0.625, curveHi: 0.875 }

/** How far a zone's slider at 100 lifts the tone `y`, both ends pinned. */
function zoneLift(zone: CurveZone, y: number): number {
  const d = (y - ZONE_CENTER[zone]) / 0.17
  return Math.min(1, 8 * y * (1 - y)) * 0.22 * Math.exp(-d * d)
}

const parametricAt = (v: ParametricValues, y: number): number => CURVE_ZONES.reduce((sum, z) => sum + ((v[z] ?? 0) / 100) * zoneLift(z, y), y)

/** May pass 1: the stages after it still see those highlights. */
export function parametricTable(v: ParametricValues): Float32Array {
  const out = new Float32Array(256)
  for (let i = 0; i < 256; i++) out[i] = Math.max(0, parametricAt(v, i / 255))
  return out
}

/** The zone a tone belongs to. */
export function parametricZone(x: number): CurveZone {
  return CURVE_ZONES[clamp(Math.floor(x * 4), 0, 3)]!
}

/** The zone's slider that takes the curve through (x, y), as far as it reaches. */
export function parametricFor(v: ParametricValues, zone: CurveZone, x: number, y: number): number {
  // Next to the pinned ends a slider moves almost nothing: no jumps there.
  const lift = Math.max(zoneLift(zone, x), 0.03)
  const rest = parametricAt({ ...v, [zone]: 0 }, x)
  return Math.round(clamp(((y - rest) / lift) * 100, -100, 100))
}
