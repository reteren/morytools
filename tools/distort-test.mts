// Distort (Ctrl + a transform handle): `node tools/distort-test.mts`.
import assert from 'node:assert/strict'

import {
  cornerAngle,
  corners,
  drag,
  fromBox,
  hitHandle,
  invertHomography,
  project,
  squareToQuad,
  transformedBounds,
  type Quad,
} from '../src/tools/editor/core/transform.ts'

const near = (a: number, b: number, eps = 1e-6) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`)

const start = fromBox({ x: 0, y: 0, width: 100, height: 50 })

// Ctrl + the south-east corner moves that corner alone.
const one = drag(start, 'se', { x: 100, y: 50 }, { x: 160, y: 90 }, { shift: false, alt: false, ctrl: true })
assert.deepEqual(corners(one), [
  { x: 0, y: 0 },
  { x: 100, y: 0 },
  { x: 160, y: 90 },
  { x: 0, y: 50 },
])
assert.deepEqual(transformedBounds(one), { x: 0, y: 0, width: 160, height: 90 })
// Without Ctrl it is the plain scale, no free corners.
assert.equal(drag(start, 'se', { x: 100, y: 50 }, { x: 160, y: 90 }, { shift: false, alt: false }).quad ?? null, null)

// The perspective lands the unit square's corners on the quad, and back.
const q = corners(one) as Quad
const H = squareToQuad(q)
for (const [u, v, i] of [[0, 0, 0], [1, 0, 1], [1, 1, 2], [0, 1, 3]] as const) {
  const p = project(H, u, v)
  near(p.x, q[i].x)
  near(p.y, q[i].y)
}
const inv = invertHomography(H)!
const mid = project(H, 0.3, 0.7)
const back = project(inv, mid.x, mid.y)
near(back.x, 0.3)
near(back.y, 0.7)

// Angles: a rectangle is 90 everywhere; the dragged corner opened up.
near(cornerAngle(corners(start) as Quad, 2), 90)
assert.ok(cornerAngle(q, 2) < 90)

// Ctrl + a side moves both of its corners.
const side = drag(start, 'e', { x: 100, y: 25 }, { x: 100, y: 45 }, { shift: false, alt: false, ctrl: true })
assert.deepEqual(corners(side).map((p) => p.y), [0, 20, 70, 50])

// Once distorted: moving shifts the quad, and the inside still grabs it.
const moved = drag(one, 'move', { x: 50, y: 25 }, { x: 60, y: 30 }, { shift: false, alt: false })
assert.deepEqual(corners(moved)[2], { x: 170, y: 95 })
assert.equal(hitHandle(moved, { x: 60, y: 30 }, 1), 'move')

// A corner without Ctrl scales the quad from the opposite corner.
const scaled = drag(one, 'se', { x: 160, y: 90 }, { x: 320, y: 180 }, { shift: false, alt: false })
const sq = corners(scaled)
assert.deepEqual(sq[0], { x: 0, y: 0 })
near(sq[2].x, 320)
near(sq[2].y, 180)

console.log('distort ok')
