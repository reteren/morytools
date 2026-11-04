import type { Mask } from './mask'

/** Closed pixel-corner loops, with the first vertex repeated at the end.
 * The selected area stays on the right; holes have opposite winding.
 * A right turn at diagonal contacts keeps 4-connected components separate.
 */
export function maskOutline(m: Mask, threshold = 128): Float32Array[] {
  const { width: w, height: h, data } = m
  const visited = new Uint8Array(w * h),
    loops: Float32Array[] = []
  const inside = (x: number, y: number): boolean => x >= 0 && y >= 0 && x < w && y < h && data[y * w + x]! >= threshold
  // Directed edges: east/top, south/right, west/bottom, north/left.
  const edge = (x: number, y: number, d: number): number => {
    const px = d === 1 || d === 2 ? x - 1 : x
    const py = d >= 2 ? y - 1 : y
    if (!inside(px, py)) return -1
    const ox = d === 1 ? px + 1 : d === 3 ? px - 1 : px
    const oy = d === 0 ? py - 1 : d === 2 ? py + 1 : py
    return inside(ox, oy) ? -1 : py * w + px
  }
  const trace = (sx: number, sy: number, startDirection: number): void => {
    let x = sx,
      y = sy,
      direction = startDirection
    const vertices: number[] = [x, y]
    do {
      const index = edge(x, y, direction)
      visited[index] = visited[index]! | (1 << direction)
      if (direction === 0) x++
      else if (direction === 1) y++
      else if (direction === 2) x--
      else y--
      let next = (direction + 1) & 3
      if (edge(x, y, next) < 0) {
        next = direction
        if (edge(x, y, next) < 0) next = (direction + 3) & 3
      }
      if (next !== direction) vertices.push(x, y)
      direction = next
    } while (x !== sx || y !== sy || direction !== startDirection)
    // The scan can start midway along a straight edge (particularly a hole's top edge).
    if (vertices[vertices.length - 2] !== sx || vertices[vertices.length - 1] !== sy) {
      vertices[0] = vertices[vertices.length - 2]!
      vertices[1] = vertices[vertices.length - 1]!
    }
    loops.push(new Float32Array(vertices))
  }
  for (let y = 0, i = 0; y < h; y++) {
    for (let x = 0; x < w; x++, i++) {
      if (data[i]! < threshold) continue
      if ((visited[i]! & 1) === 0 && !inside(x, y - 1)) trace(x, y, 0)
      if ((visited[i]! & 2) === 0 && !inside(x + 1, y)) trace(x + 1, y, 1)
      if ((visited[i]! & 4) === 0 && !inside(x, y + 1)) trace(x + 1, y + 1, 2)
      if ((visited[i]! & 8) === 0 && !inside(x - 1, y)) trace(x, y + 1, 3)
    }
  }
  return loops
}
