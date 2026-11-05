import assert from 'node:assert/strict'
import { performance } from 'node:perf_hooks'
import { applyGradientMap, gradientLut, renderGradientPixels, sampleGradient, type Gradient, type GradientParams, type GradientStyle } from '../src/tools/editor/core/gradient.ts'

const gradient: Gradient = {
  colorStops: [{ position: 0, color: [0, 0, 0] }, { position: 1, color: [255, 255, 255] }],
  opacityStops: [],
}
const params: GradientParams = { angle: 0, scale: 100, reverse: false }
const near = (actual: number, expected: number, tolerance = 1) => assert.ok(Math.abs(actual - expected) <= tolerance, `${actual} should be within ${tolerance} of ${expected}`)
const pixel = (data: Uint8ClampedArray, width: number, x: number, y: number) => data[(y * width + x) * 4]!

assert.deepEqual(sampleGradient(gradient, 0), [0, 0, 0, 1])
assert.deepEqual(sampleGradient(gradient, 1), [255, 255, 255, 1])
near(sampleGradient(gradient, 0.5)[0], 128)
const midpoint: Gradient = { colorStops: [{ position: 0, color: [0, 0, 0], midpoint: 0.25 }, { position: 1, color: [255, 255, 255] }], opacityStops: [{ position: 0, alpha: 0, midpoint: 0.25 }, { position: 1, alpha: 1 }] }
near(sampleGradient(midpoint, 0.25)[0], 128)
near(sampleGradient(midpoint, 0.25)[3], 0.5, 0.005)
assert.equal(gradientLut(midpoint, 256).length, 1024)
assert.equal(gradientLut(midpoint, 1024).length, 4096)

function render(style: GradientStyle): Uint8ClampedArray {
  const data = new Uint8ClampedArray(5 * 5 * 4)
  renderGradientPixels(data, gradient, style, params, 5, 5)
  return data
}
const linear = render('linear')
near(pixel(linear, 5, 0, 2), 0)
near(pixel(linear, 5, 2, 2), 128)
near(pixel(linear, 5, 4, 2), 255)
const moved = new Uint8ClampedArray(5 * 5 * 4)
renderGradientPixels(moved, gradient, 'linear', { ...params, angle: 90, center: { x: 2, y: 0 } }, 5, 5)
near(pixel(moved, 5, 2, 0), 128)
near(pixel(moved, 5, 2, 4), 255)
const radial = render('radial')
near(pixel(radial, 5, 2, 2), 0)
near(pixel(radial, 5, 0, 0), 255)
const reflected = render('reflected')
near(pixel(reflected, 5, 2, 2), 0)
near(pixel(reflected, 5, 0, 2), 255)
near(pixel(reflected, 5, 4, 2), 255)
const diamond = render('diamond')
near(pixel(diamond, 5, 2, 2), 0)
near(pixel(diamond, 5, 4, 2), 128)
near(pixel(diamond, 5, 4, 4), 255)
const angle = render('angle')
near(pixel(angle, 5, 4, 2), 0)
near(pixel(angle, 5, 2, 4), 64)
near(pixel(angle, 5, 0, 2), 128)
near(pixel(angle, 5, 2, 0), 191)
const duplicate: Gradient = { colorStops: [{ position: 0, color: [255, 0, 0] }, { position: 0, color: [0, 0, 0] }, { position: 1, color: [255, 255, 255] }], opacityStops: [] }
assert.deepEqual(sampleGradient(duplicate, 0), [0, 0, 0, 1])
const reversed = new Uint8ClampedArray(5 * 5 * 4)
renderGradientPixels(reversed, gradient, 'linear', { ...params, reverse: true }, 5, 5)
near(pixel(reversed, 5, 0, 2), 255)

const ramp = { width: 4, height: 1, data: new Uint8ClampedArray([0, 0, 0, 255, 85, 85, 85, 128, 170, 170, 170, 64, 255, 255, 255, 0]) } as ImageData
applyGradientMap(ramp, gradient)
for (let x = 0; x < 4; x++) {
  near(ramp.data[x * 4]!, x * 85)
  assert.equal(ramp.data[x * 4 + 3], [255, 128, 64, 0][x])
}
const half: Gradient = { colorStops: [{ position: 0, color: [255, 0, 0] }, { position: 1, color: [255, 0, 0] }], opacityStops: [{ position: 0, alpha: 0.5 }] }
const grey = { width: 1, height: 1, data: new Uint8ClampedArray([100, 100, 100, 77]) } as ImageData
applyGradientMap(grey, half)
near(grey.data[0]!, 178)
near(grey.data[1]!, 50)
assert.equal(grey.data[3], 77)
const gradientValue = { gradient, style: 'diamond' as const, params: { angle: 31, scale: 140, reverse: true, center: { x: 17, y: 23 } } }
assert.deepEqual(JSON.parse(JSON.stringify(gradientValue)), gradientValue)

const size = 4000
const large = new Uint8ClampedArray(size * size * 4)
const startRender = performance.now()
renderGradientPixels(large, gradient, 'linear', params, size, size)
const renderMs = performance.now() - startRender
const startMap = performance.now()
applyGradientMap({ width: size, height: size, data: large } as ImageData, gradient)
const mapMs = performance.now() - startMap
console.log(`gradient 4000x4000: render ${renderMs.toFixed(0)} ms, map ${mapMs.toFixed(0)} ms`)
console.log('gradient tests passed')
