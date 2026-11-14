/**
 * Bitmap mode: a glyph is a set of filled cells `[column, row]`, row 0 sits
 * on the baseline, rows grow upwards. `grid` cells span one em.
 */

export type Cell = [number, number]

export const key = (c: number, r: number): string => `${c},${r}`
export const parse = (k: string): Cell => k.split(',').map(Number) as Cell

/** Cell size in font units. */
export const cellSize = (grid: number): number => 1000 / grid

/** Cells of a straight line between two cells (Bresenham). */
export function lineCells(a: Cell, b: Cell): Cell[] {
  const out: Cell[] = []
  let [x, y] = a
  const dx = Math.abs(b[0] - x)
  const dy = -Math.abs(b[1] - y)
  const sx = x < b[0] ? 1 : -1
  const sy = y < b[1] ? 1 : -1
  let err = dx + dy
  for (;;) {
    out.push([x, y])
    if (x === b[0] && y === b[1]) return out
    const e2 = 2 * err
    if (e2 >= dy) {
      err += dy
      x += sx
    }
    if (e2 <= dx) {
      err += dx
      y += sy
    }
  }
}

/** The square brush of `size` cells around a cell. */
export function brushCells([c, r]: Cell, size: number): Cell[] {
  const out: Cell[] = []
  const from = -Math.floor((size - 1) / 2)
  for (let i = 0; i < size; i++) for (let j = 0; j < size; j++) out.push([c + from + i, r + from + j])
  return out
}

/**
 * The 4-connected area of cells in the same state as `start`, inside the
 * box [c0, c1) × [r0, r1): what a fill bucket turns over.
 */
export function floodArea(cells: Set<string>, start: Cell, box: [number, number, number, number]): Cell[] {
  const [c0, r0, c1, r1] = box
  const inside = (c: number, r: number) => c >= c0 && c < c1 && r >= r0 && r < r1
  if (!inside(...start)) return []
  const filled = cells.has(key(...start))
  const seen = new Set<string>([key(...start)])
  const out: Cell[] = []
  const todo: Cell[] = [start]
  while (todo.length) {
    const [c, r] = todo.pop()!
    out.push([c, r])
    for (const [nc, nr] of [
      [c + 1, r],
      [c - 1, r],
      [c, r + 1],
      [c, r - 1],
    ] as Cell[]) {
      const k = key(nc, nr)
      if (!inside(nc, nr) || seen.has(k) || cells.has(k) !== filled) continue
      seen.add(k)
      todo.push([nc, nr])
    }
  }
  return out
}

/** Cells moved to another resolution, so the letter keeps its size. */
export function resample(cells: Cell[], from: number, to: number): Cell[] {
  if (cells.length === 0 || from === to) return cells
  const set = new Set(cells.map((c) => key(...c)))
  const k = to / from
  const xs = cells.map((c) => c[0])
  const ys = cells.map((c) => c[1])
  const out: Cell[] = []
  for (let c = Math.floor(Math.min(...xs) * k); c < Math.ceil((Math.max(...xs) + 1) * k); c++) {
    for (let r = Math.floor(Math.min(...ys) * k); r < Math.ceil((Math.max(...ys) + 1) * k); r++) {
      if (set.has(key(Math.floor((c + 0.5) / k), Math.floor((r + 0.5) / k)))) out.push([c, r])
    }
  }
  return out
}
