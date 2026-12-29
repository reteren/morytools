// node tools/glitchery-test.mts
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { registerHooks } from 'node:module'

// The core modules import each other without the extension.
registerHooks({
  resolve: (specifier, context, next) => next(context.parentURL?.includes('/src/tools/editor/core/') && /^\.\/[^.]+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
})
const g = await import('../src/tools/editor/core/glitchery.ts')
const { offMask, offSet } = await import('../src/tools/editor/core/paneleffect.ts')

// ---- names -----------------------------------------------------------------
const names = ['p.seed', ...g.GLITCH_PRESET_IDS.map((id) => `preset.${id}`)]
for (const s of g.GLITCH_SECTIONS) {
  names.push(`section.${s.id}`)
  for (const k of s.knobs) {
    names.push(`p.${k.key}`)
    if (k.options && !k.optionNames) names.push(...k.options.filter((o) => !/^\d+$/.test(o)).map((o) => `${k.key}.${o}`))
  }
}
const locales = new URL('../src/lib/i18n/locales/', import.meta.url)
for (const file of readdirSync(locales)) {
  const texts = JSON.parse(readFileSync(new URL(file, locales), 'utf8'))
  assert.deepEqual(names.filter((n) => !texts[`editor.glitch.${n}`]), [], file)
  for (const b of g.GLITCH_BLENDS) assert.ok(texts[`editor.blendMode.${b}`], b)
}
assert.equal(new Set(g.GLITCH_KNOBS.map((k) => k.key)).size, g.GLITCH_KNOBS.length, 'a key is used twice')

// ---- values ----------------------------------------------------------------
const zero = g.glitchDefaults()
assert.ok(g.glitchIsIdentity(zero))
assert.ok(g.glitchIsIdentity({ ...zero, blockSize: 3, seed: 77, overflow: 1, chromaLuma: 0.5 }), 'passive knobs alone change nothing')
for (const s of g.GLITCH_SECTIONS) for (const k of s.knobs) if (k.parent) assert.ok(s.knobs.some((p) => p.key === k.parent), `${k.key} hangs on nothing`)
const inRange = (v: Record<string, number>): void => {
  for (const k of g.GLITCH_KNOBS) assert.ok(v[k.key]! >= k.min && v[k.key]! <= k.max && (k.step < 1 || Number.isInteger(v[k.key])), `${k.key} = ${v[k.key]}`)
}
for (const id of g.GLITCH_PRESET_IDS) {
  const v = g.glitchPreset(id, 5)
  assert.deepEqual(Object.keys(v).sort(), Object.keys(zero).sort(), id)
  inRange(v)
  assert.ok(!g.glitchIsIdentity(v), id)
  assert.equal(g.glitchPresetOf(v), id)
}
const random = g.randomFrom(3)
for (let i = 0; i < 300; i++) {
  const v = g.glitchSurprise(random)
  inRange(v)
  assert.ok(!g.glitchIsIdentity(v))
}
assert.equal(g.glitchPresetOf({ ...zero, xor: 3 }), null)
assert.deepEqual(g.glitchValues({ compression: 500, blockSize: 'x', split: Number.NaN }), { ...zero, compression: 100 })
const off = new Set(['resolution', 'output'])
assert.deepEqual(offSet(g.GLITCH_SECTIONS, offMask(g.GLITCH_SECTIONS, off)), off)

// ---- resolution --------------------------------------------------------------
assert.deepEqual(g.glitchSize({ ...zero, resolution: 300 }, 2048, 1152), [300, 169])
assert.deepEqual(g.glitchSize({ ...zero, resolution: 300 }, 1152, 2048), [169, 300])
assert.deepEqual(g.glitchSize({ ...zero, resolution: 300 }, 200, 100), [200, 100], 'never enlarges')
assert.deepEqual(g.glitchSize({ ...zero, resolution: 300 }, 9000, 2), [300, 1])

// ---- tables ----------------------------------------------------------------
assert.deepEqual(g.ZIGZAG.slice(0, 10), [0, 1, 8, 16, 9, 2, 3, 10, 17, 24])
assert.deepEqual([...g.ZIGZAG].sort((a, b) => a - b), Array.from({ length: 64 }, (_, i) => i))
const clean = g.quantTables({ ...zero, compression: 50 })
assert.deepEqual([...clean.slice(0, 4)], [16, 16, 17, 17], 'quality 50 is the table of the standard')
for (let i = 0; i < 256; i += 2) assert.equal(clean[i], clean[i + 1], 'the decoder has the same table')
const one = g.quantTables({ ...zero, compression: 50, qtcPos: 2, qtcValue: 200, qtcTarget: 1 })
assert.equal(one[8 * 4 + 1], 200)
assert.equal(one[8 * 4 + 3], clean[8 * 4 + 3])

// ---- the stream --------------------------------------------------------------
const bad = { ...zero, corruption: 60, lost: 40, seed: 9 }
const a = g.walkStream(bad, 60, 40)
assert.deepEqual(a, g.walkStream(bad, 60, 40), 'one seed, one damage')
assert.notDeepEqual(a.shift, g.walkStream({ ...bad, seed: 10 }, 60, 40).shift)
for (let i = 0; i < 60 * 40; i++) {
  assert.ok(a.from[i * 4]! >= 0 && a.from[i * 4]! < 60 && a.from[i * 4 + 1]! >= 0 && a.from[i * 4 + 1]! < 40)
  if (a.shift[i * 4 + 3] === 0) assert.deepEqual([a.from[i * 4], a.from[i * 4 + 1], a.shift[i * 4]], [i % 60, Math.floor(i / 60), 0], 'whole blocks stay')
}
const touched = (v: Record<string, number>, cols = 60, rows = 40): number[] => {
  const d = g.walkStream(v, cols, rows)
  return Array.from({ length: cols * rows }, (_, i) => i).filter((i) => d.shift[i * 4 + 3]! > 0)
}
for (let seed = 1; seed < 40; seed++) assert.ok(touched({ ...zero, corruption: 1, seed }).length > 0, 'a little damage is still damage')
assert.ok(touched({ ...bad, dmgStart: 50, dmgEnd: 75 }).every((i) => i >= 1200 && i < 1800))
assert.ok(touched({ ...zero, corruption: 80, seed: 2 }).length > touched({ ...zero, corruption: 10, seed: 2 }).length)
assert.ok(touched({ ...bad, scan: 1 }, 1, 1).length === 1)

console.log(`glitchery: ${g.GLITCH_KNOBS.length} knobs, ${g.GLITCH_PRESET_IDS.length} presets, all checks passed`)
