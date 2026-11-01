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
