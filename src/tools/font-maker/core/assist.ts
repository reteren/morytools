/**
 * The Font Maker brush (D-103). A stroke is a chain of discs `[x, y, radius]`
 * joined by tapered capsules (the hull of each two neighbours), the shape
 * Rust paints for the font. Joins and ends are round at any turn, so a quick
 * zigzag keeps round corners and the width never notches.
 *
 * The chain grows from its start: everything but the tip is final as soon
 * as it is made, so the canvas paints each piece once and repaints only the
 * tip (`settled`, `tip()`), however long the stroke gets.
 *
 * Without hand assist the brush is even: the Size slider along a curve
 * through the samples (a fast mouse reports points far apart; a centripetal
 * Catmull–Rom curve keeps them from turning into corners). Hand assist adds:
 *   streamline  the line follows the pointer on a rope (an average over the
 *               distance moved), evening out the hand; the tip still
 *               reaches the pointer;
 *   smoothing   how gradually the width follows speed and pressure;
 *   tapers      the width grows from the start and fades to the end;
 *   speed       faster is thinner, and a pen's pressure counts too.
 *
 * Points are screen pixels, so the feel does not change with zoom; the
 * caller turns the finished chain into font units.
 */

export interface PenSettings {
  assist: boolean
  /** 0..0.99: how strongly the hand's wobble is evened out. */
  streamline: number
  /** 0..0.99: how gradually the width changes. */
  smoothing: number
  /** Taper lengths, font units (0: round end). */
  taperStart: number
  taperEnd: number
  /** Width from speed: faster is thinner. */
  simulatePressure: boolean
  /** 0..1: how much thinner a fast stroke gets (1: down to a sixth). */
  speed: number
}

/** Hand assist is off until asked for (the author, 3.4.0); the rest is the author's choice of 2.10.1. */
export const DEFAULT_PEN: PenSettings = {
  assist: false,
  streamline: 0.64,
  smoothing: 0.5,
  taperStart: 160,
  taperEnd: 70,
  simulatePressure: true,
  speed: 0.7,
}

/** A disc of the chain: x, y and radius. */
export type ChainPoint = [number, number, number]

export interface BrushOptions {
  /** The brush radius, screen px. */
  radius: number
  pen: PenSettings
  /** Screen px per font unit: tapers are in font units. */
  pxPerUnit: number
  /** An even line (no hand assist, or the eraser). */
  even: boolean
  /** The pointer is a pen that reports pressure. */
  realPressure: boolean
}

/** Speed, screen px per ms, at which a stroke is as thin as the slider allows. */
const FAST = 2.2
/** How much a pen's pressure changes the width (a mouse has none). */
const PRESSURE = 0.6
/** Time over which the speed is averaged, ms. */
const SPEED_MS = 40
/** Spacing of the samples the curve goes through, and of the chain's discs, px. */
const STEP = 2
/** The thinnest a tapered end gets, px. */
const MIN_RADIUS = 0.4

/** How far the line trails the pointer on its rope, px. */
const ropeLength = (streamline: number) => 16 * streamline * streamline
/** Over how much of the stroke the width settles on a new value, px. */
const widthLength = (smoothing: number) => 48 * smoothing * smoothing

const easeStart = (t: number) => t * (2 - t)
const easeEnd = (t: number) => 1 - (1 - t) ** 3

/** A sample the curve goes through, with the width it asks for (1: the brush). */
interface Knot {
  x: number
  y: number
  w: number
}

/** Where the chain's making stands: carried on by the tip without changing it. */
interface Walk {
  len: number
  width: number
  x: number
  y: number
}

export class Brush {
  /** The discs made so far; those before `settled` are final. */
  readonly chain: ChainPoint[] = []
  /** Distance along the stroke to each disc, px. */
  private lens: number[] = []
  private knots: Knot[] = []
  /** Curve segments already turned into discs (segment i runs knots i → i+1). */
  private done = 0
  private walk: Walk | null = null
  /** The pointer and the point on the rope. */
  private px: number
  private py: number
  private pt: number
  private fx: number
  private fy: number
  private w: number
  private speed = 0
  private rope: number
  private widthLen: number
  private taperStart: number
  private taperEnd: number
  private o: BrushOptions

  constructor(o: BrushOptions, x: number, y: number, pressure: number, time: number) {
    this.o = o
    const assist = !o.even
    this.rope = assist ? ropeLength(o.pen.streamline) : 0
    this.widthLen = assist ? widthLength(o.pen.smoothing) : 0
    this.taperStart = assist ? Math.max(0, o.pen.taperStart) * o.pxPerUnit : 0
    this.taperEnd = assist ? Math.max(0, o.pen.taperEnd) * o.pxPerUnit : 0
    this.px = this.fx = x
    this.py = this.fy = y
    this.pt = time
    this.w = this.widthAt(pressure, 0)
    this.knots.push({ x, y, w: this.w })
  }

  /** Width factor of a sample: a pen's pressure and the speed (through its slider). */
  private widthAt(pressure: number, speed: number): number {
    if (this.o.even) return 1
    const fromPressure = this.o.realPressure ? 1 - PRESSURE * (1 - 2 * pressure) : 1
    let fromSpeed = 1
    if (this.o.pen.simulatePressure) {
      const k = Math.min(1, speed / FAST)
      fromSpeed = 1 - this.o.pen.speed * 0.85 * k * k * (3 - 2 * k)
    }
    return Math.min(2, Math.max(0.05, fromPressure * fromSpeed))
  }

  add(x: number, y: number, pressure: number, time: number): void {
    const moved = Math.hypot(x - this.px, y - this.py)
    if (moved < 0.25) return
    const dt = Math.max(1, time - this.pt)
    this.speed += (moved / dt - this.speed) * (1 - Math.exp(-dt / SPEED_MS))
    this.px = x
    this.py = y
    this.pt = time
    this.w = this.widthAt(pressure, this.speed)
    if (this.rope > 0) {
      const k = 1 - Math.exp(-moved / this.rope)
      this.fx += (x - this.fx) * k
      this.fy += (y - this.fy) * k
    } else {
      this.fx = x
      this.fy = y
    }
    const last = this.knots[this.knots.length - 1]!
    if (Math.hypot(this.fx - last.x, this.fy - last.y) < STEP) return
    this.knots.push({ x: this.fx, y: this.fy, w: this.w })
    // A segment is final once the knot after its end is known.
    while (this.done < this.knots.length - 2) {
      this.walk = this.segment(this.knots, this.done, this.walk, this.chain, this.lens)
      this.done++
    }
  }

  /** Discs before this index are final, end taper and all: the canvas can keep them. */
  get settled(): number {
    if (this.taperEnd <= 0) return this.chain.length
    // The finished stroke is at least as long as what is made now.
    const end = this.lens[this.lens.length - 1] ?? 0
    let i = this.chain.length
    while (i > 0 && end - this.lens[i - 1]! < this.taperEnd) i--
    return i
  }

  /**
   * The stroke from the last settled disc to the pointer, as it would end
   * now (end taper applied). Starts with the disc at `settled - 1`.
   */
  tip(): ChainPoint[] {
    return this.tail(Math.max(0, this.settled - 1))
  }

  /** The whole stroke as it ends here. */
  finish(): ChainPoint[] {
    const all = this.tail(0)
    const first = this.knots[0]!
    const lens = this.tailLens
    if (all.length === 0 || (lens[lens.length - 1] ?? 0) < 1) {
      // A click: a dot the size of the brush.
      return [[first.x, first.y, Math.max(MIN_RADIUS, this.o.radius * first.w)]]
    }
    return all
  }

  /** Lengths of the points `tail` returned last. */
  private tailLens: number[] = []

  /** Chain points from `from` on, then the rest of the curve to the pointer, end taper applied. */
  private tail(from: number): ChainPoint[] {
    const out = this.chain.slice(from).map((p) => [...p] as ChainPoint)
    const lens = this.lens.slice(from)
    // The knots the unfinished segments need, then the point on the rope and the pointer.
    const base = Math.max(0, this.done - 1)
    const knots = this.knots.slice(base)
    const add = (x: number, y: number, w: number) => {
      const last = knots[knots.length - 1]!
      if (Math.hypot(x - last.x, y - last.y) >= 0.5) knots.push({ x, y, w })
      else last.w = w
    }
    add(this.fx, this.fy, this.w)
    add(this.px, this.py, this.w)
    let walk = this.walk ? { ...this.walk } : null
    for (let i = this.done - base; i < knots.length - 1; i++) walk = this.segment(knots, i, walk, out, lens)
    if (out.length === 0) {
      // Not moved yet: the first knot alone.
      const k = knots[0]!
      out.push([k.x, k.y, Math.max(MIN_RADIUS, this.o.radius * k.w * (this.taperStart > 0 ? 0 : 1))])
      lens.push(0)
    }
    if (this.taperEnd > 0) {
      const end = lens[lens.length - 1]!
      for (let i = 0; i < out.length; i++) {
        const left = end - lens[i]!
        if (left < this.taperEnd) out[i]![2] = Math.max(MIN_RADIUS, out[i]![2] * easeEnd(left / this.taperEnd))
      }
    }
    this.tailLens = lens
    return out
  }

  /**
   * Segment `i` of the curve through `knots` as discs, a disc every `STEP`
   * px or closer, appended to `out` (with their lengths to `lens`). Returns
   * the walk to carry on from.
   */
  private segment(knots: Knot[], i: number, walk: Walk | null, out: ChainPoint[], lens: number[]): Walk {
    const p0 = knots[Math.max(0, i - 1)]!
    const p1 = knots[i]!
    const p2 = knots[i + 1]!
    const p3 = knots[Math.min(knots.length - 1, i + 2)]!
    let w = walk ?? { len: 0, width: p1.w, x: p1.x, y: p1.y }
    if (!walk) this.emit(w, p1.x, p1.y, p1.w, out, lens, true)
    const knot = (a: Knot, b: Knot) => Math.max(1e-4, Math.sqrt(Math.hypot(b.x - a.x, b.y - a.y)))
    const t1 = knot(p0, p1)
    const t2 = t1 + knot(p1, p2)
    const t3 = t2 + knot(p2, p3)
    const n = Math.min(64, Math.max(1, Math.ceil(Math.hypot(p2.x - p1.x, p2.y - p1.y) / STEP)))
    for (let k = 1; k <= n; k++) {
      const t = t1 + ((t2 - t1) * k) / n
      // Barry–Goldman pyramid; the outer knots are 0 and t3.
      const lerp = (ax: number, ay: number, bx: number, by: number, ta: number, tb: number): [number, number] => {
        const u = tb === ta ? 0 : (t - ta) / (tb - ta)
        return [ax + (bx - ax) * u, ay + (by - ay) * u]
      }
      const a1 = lerp(p0.x, p0.y, p1.x, p1.y, 0, t1)
      const a2 = lerp(p1.x, p1.y, p2.x, p2.y, t1, t2)
      const a3 = lerp(p2.x, p2.y, p3.x, p3.y, t2, t3)
      const b1 = lerp(a1[0], a1[1], a2[0], a2[1], 0, t2)
      const b2 = lerp(a2[0], a2[1], a3[0], a3[1], t1, t3)
      const [x, y] = lerp(b1[0], b1[1], b2[0], b2[1], t1, t2)
      // The width follows the samples straight, never overshooting.
      w = this.emit(w, x, y, p1.w + ((p2.w - p1.w) * k) / n, out, lens, false)
    }
    return w
  }

  /** One disc: the width eased along the distance, the start taper on it. */
  private emit(w: Walk, x: number, y: number, target: number, out: ChainPoint[], lens: number[], first: boolean): Walk {
    const ds = first ? 0 : Math.hypot(x - w.x, y - w.y)
    const len = w.len + ds
    const width = this.widthLen > 0 && !first ? w.width + (target - w.width) * (1 - Math.exp(-ds / this.widthLen)) : target
    const start = this.taperStart > 0 ? easeStart(Math.min(1, len / this.taperStart)) : 1
    out.push([x, y, Math.max(MIN_RADIUS, this.o.radius * width * start)])
    lens.push(len)
    return { len, width, x, y }
  }
}

/** A ruler line from `a` to `b`, screen px: even, or with hand assist the tapers. */
export function lineChain(a: [number, number], b: [number, number], o: BrushOptions): ChainPoint[] {
  const len = Math.hypot(b[0] - a[0], b[1] - a[1])
  if (len < 1) return [[a[0], a[1], o.radius]]
  const ts = o.even ? 0 : Math.max(0, o.pen.taperStart) * o.pxPerUnit
  const te = o.even ? 0 : Math.max(0, o.pen.taperEnd) * o.pxPerUnit
  const n = Math.max(1, Math.ceil(len / STEP))
  const out: ChainPoint[] = []
  for (let i = 0; i <= n; i++) {
    const s = (len * i) / n
    const start = ts > 0 ? easeStart(Math.min(1, s / ts)) : 1
    const end = te > 0 ? easeEnd(Math.min(1, (len - s) / te)) : 1
    out.push([a[0] + ((b[0] - a[0]) * i) / n, a[1] + ((b[1] - a[1]) * i) / n, Math.max(MIN_RADIUS, o.radius * start * end)])
  }
  return out
}

/**
 * Fewer discs, the shape within `tol` (Ramer–Douglas–Peucker, a radius that
 * strays counting like a point that strays).
 */
export function simplify(chain: ChainPoint[], tol: number): ChainPoint[] {
  if (chain.length <= 2) return chain.slice()
  const keep = new Uint8Array(chain.length)
  keep[0] = 1
  keep[chain.length - 1] = 1
  const stack: [number, number][] = [[0, chain.length - 1]]
  while (stack.length) {
    const [a, b] = stack.pop()!
    const A = chain[a]!
    const B = chain[b]!
    const dx = B[0] - A[0]
    const dy = B[1] - A[1]
    const len2 = dx * dx + dy * dy
    let worst = -1
    let at = -1
    for (let i = a + 1; i < b; i++) {
      const P = chain[i]!
      const t = len2 > 0 ? Math.min(1, Math.max(0, ((P[0] - A[0]) * dx + (P[1] - A[1]) * dy) / len2)) : 0
      const off = Math.hypot(A[0] + dx * t - P[0], A[1] + dy * t - P[1]) + Math.abs(A[2] + (B[2] - A[2]) * t - P[2])
      if (off > worst) {
        worst = off
        at = i
      }
    }
    if (worst > tol) {
      keep[at] = 1
      stack.push([a, at], [at, b])
    }
  }
  return chain.filter((_, i) => keep[i])
}

/** The end of a straight line from `a` towards `b`, its angle snapped to 15°. */
export function snapAngle(a: { x: number; y: number }, b: { x: number; y: number }): { x: number; y: number } {
  const len = Math.hypot(b.x - a.x, b.y - a.y)
  const step = Math.PI / 12
  const angle = Math.round(Math.atan2(b.y - a.y, b.x - a.x) / step) * step
  return { x: a.x + Math.cos(angle) * len, y: a.y + Math.sin(angle) * len }
}

/** `y` moved onto the nearest guide closer than `tolerance`. */
export function snapToGuides(y: number, guides: number[], tolerance: number): number {
  let best = y
  let gap = tolerance
  for (const g of guides) {
    if (Math.abs(g - y) < gap) {
      gap = Math.abs(g - y)
      best = g
    }
  }
  return best
}

/** Mirrored across the vertical line x = axis. */
export function mirrorChain(points: ChainPoint[], axis: number): ChainPoint[] {
  return points.map(([x, y, r]) => [2 * axis - x, y, r])
}
