// node tools/floating-test.mts — where a pop-up goes in the window (src/lib/floating.ts).
import assert from 'node:assert/strict'
import { placeFloating } from '../src/lib/floating.ts'

// Room below and right: exactly at the point.
assert.deepEqual(placeFloating({ x: 100, y: 200 }, 190, 220, 1180, 810), { left: 100, top: 200 })

// The author's case (3.3.4): a 221 px layer menu at y 650 in an 810 px window
// (650 + 221 > 806). Flip: it opens above the cursor. Without flip: it slides
// up to 4 px from the edge. 1007 + 189 > 1176: to the left as well.
assert.deepEqual(placeFloating({ x: 1007, y: 650, flip: true }, 189, 221, 1180, 810), { left: 818, top: 429 })
assert.deepEqual(placeFloating({ x: 1007, y: 650 }, 189, 221, 1180, 810), { left: 987, top: 585 })
// It fits below the cursor: no flip (572 + 221 = 793 <= 806).
assert.deepEqual(placeFloating({ x: 900, y: 572, flip: true }, 189, 221, 1180, 810), { left: 900, top: 572 })

// No room on either side of the point: inside the window, from the far edge.
assert.deepEqual(placeFloating({ x: 50, y: 100, flip: true }, 190, 300, 1180, 320), { left: 50, top: 16 })

// Taller than the window: pinned to the top margin, never off the top.
assert.deepEqual(placeFloating({ x: 10, y: 10, flip: true }, 100, 900, 1180, 810), { left: 10, top: 4 })

// A point off the window (negative): kept at the margin.
assert.deepEqual(placeFloating({ x: -20, y: -5 }, 100, 100, 1180, 810), { left: 4, top: 4 })

console.log('floating ok')
