/**
 * Deals a rust frame for one plate (docs/FOUNDRY.md): each side takes its own
 * kind of rust (1..5) and its own offset along the edge, and the plate its own
 * sheet of steel and offset, so no two plates on screen share a frame. The
 * same seed always deals the same frame, so a plate keeps its look between
 * visits. Large plates ask for two layers: a second kind under the first on
 * every side, so long edges mix two crusts. Returns an inline style string of CSS custom properties read by
 * `.plate.rusted` in global.css.
 */

const KINDS = 5
const STRIP = 768 // px, one repeat of an edge strip
const SHEETS = ['--tx-plate', '--tx-plate-2', '--tx-plate-3']

/** mulberry32: tiny, good enough to scatter a few choices. */
function random(seed: number): () => number {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

/** A stable number for a string seed (a tool id). */
export function seedOf(text: string): number {
  let h = 2166136261
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619)
  return h >>> 0
}

export function rustStyle(seed: number, layers: 1 | 2 = 1): string {
  const next = random(seed)
  const pick = (n: number) => Math.floor(next() * n)
  const parts: string[] = []
  let previous = -1
  for (const side of ['t', 'r', 'b', 'l']) {
    // Neighbouring sides differ, so a corner never shows the same crust twice.
    let kind = pick(KINDS)
    if (kind === previous) kind = (kind + 1 + pick(KINDS - 1)) % KINDS
    previous = kind
    parts.push(`--rust-${side}: var(--rust-${kind + 1}-${side})`)
    parts.push(`--rust-o${side}: ${-pick(STRIP / 2) * 2}px`)
    if (layers === 2) {
      // A second crust of another kind under the first, shifted along the edge.
      const second = (kind + 1 + pick(KINDS - 1)) % KINDS
      parts.push(`--rust-${side}2: var(--rust-${second + 1}-${side})`)
      parts.push(`--rust-o${side}2: ${-pick(STRIP / 2) * 2}px`)
    }
  }
  parts.push(`--plate-tx: var(${SHEETS[pick(SHEETS.length)]})`)
  parts.push(`--plate-at: ${-pick(128) * 2}px ${-pick(128) * 2}px`)
  return parts.join('; ')
}

/**
 * How rusted each side is: 0 clean, 1 rust in spots, 2 patchy, 3 thick,
 * 4 crusted (two thick crusts on top of each other). Order: top, right,
 * bottom, left. Hand-dealt so neighbours on the home grid never look alike:
 * every card has its own heavy side and its own light (or clean) one.
 * The top is never crusted (4): the serial number sits in that corner.
 */
const PROFILES: [number, number, number, number][] = [
  [2, 0, 4, 1],
  [1, 3, 4, 2],
  [0, 2, 3, 4],
  [3, 0, 1, 2],
  [2, 4, 0, 1],
  [3, 2, 4, 1],
  [1, 0, 4, 3],
  [3, 1, 0, 4],
  [0, 4, 2, 1],
  [2, 1, 4, 0],
  [3, 4, 1, 0],
  [1, 4, 3, 0],
  [3, 2, 0, 1],
  [0, 1, 3, 4],
]

/** Kinds by weight (see tools/gen_textures.py FRAMES): 5 spots, 3 stains, 2 patchy, 1 old crust, 4 mill scale. */
const LIGHT = [5, 3]
const HEAVY = [1, 4]

/**
 * A rust frame for one of many small plates in a row (the home grid): like
 * {@link rustStyle}, but each side gets its own amount of rust from a profile
 * picked by `index`, so the plates differ at a glance, not only in the
 * position of their dents. `seed` still picks kinds and offsets.
 */
export function variedRustStyle(seed: number, index: number): string {
  const next = random(seed)
  const pick = (n: number) => Math.floor(next() * n)
  const profile = PROFILES[index % PROFILES.length]!
  const parts: string[] = []
  ;(['t', 'r', 'b', 'l'] as const).forEach((side, i) => {
    const level = profile[i]!
    const first = level === 0 ? null : level === 1 ? LIGHT[pick(2)]! : level === 2 ? 2 : HEAVY[pick(2)]!
    const second = level === 4 ? HEAVY.find((k) => k !== first)! : null
    parts.push(`--rust-${side}: ${first ? `var(--rust-${first}-${side})` : 'none'}`)
    parts.push(`--rust-o${side}: ${-pick(STRIP / 2) * 2}px`)
    parts.push(`--rust-${side}2: ${second ? `var(--rust-${second}-${side})` : 'none'}`)
    parts.push(`--rust-o${side}2: ${-pick(STRIP / 2) * 2}px`)
  })
  parts.push(`--plate-tx: var(${SHEETS[pick(SHEETS.length)]})`)
  parts.push(`--plate-at: ${-pick(128) * 2}px ${-pick(128) * 2}px`)
  return parts.join('; ')
}

/**
 * Light rust for a plate that should stay mostly clean (the home title bar):
 * spots and stains only, one crust per side.
 */
export function lightRustStyle(seed: number): string {
  const next = random(seed)
  const pick = (n: number) => Math.floor(next() * n)
  const parts: string[] = []
  for (const side of ['t', 'r', 'b', 'l']) {
    parts.push(`--rust-${side}: var(--rust-${LIGHT[pick(LIGHT.length)]}-${side})`)
    parts.push(`--rust-o${side}: ${-pick(STRIP / 2) * 2}px`)
  }
  parts.push(`--plate-tx: var(${SHEETS[pick(SHEETS.length)]})`)
  parts.push(`--plate-at: ${-pick(128) * 2}px ${-pick(128) * 2}px`)
  return parts.join('; ')
}
