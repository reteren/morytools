// Writes src/lib/selftest-editor-ref.json from a Windows self-test zip: the
// reference a Mac (or any other WebView) is compared with (selftest-editor.ts).
//
//   morytools.exe --self-test-window      (or Settings → About → Run self-test)
//   node tools/selftest-editor-ref.mjs <morytools-self-test-*.zip>
//
// Run it only on Windows, and only when a change to the Editor is meant to
// change how it draws: the reference is what "right" means for the other side.

import { readFileSync, writeFileSync } from 'node:fs'
import { inflateRawSync } from 'node:zlib'

/** One file out of a zip, through its central directory (the self-test zip: stored or deflated). */
function unzipOne(path, name) {
  const zip = readFileSync(path)
  const end = zip.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]))
  if (end < 0) throw new Error(`${path} is not a zip`)
  let at = zip.readUInt32LE(end + 16)
  for (let i = 0; i < zip.readUInt16LE(end + 10); i++) {
    const method = zip.readUInt16LE(at + 10)
    const size = zip.readUInt32LE(at + 20)
    const nameLen = zip.readUInt16LE(at + 28)
    const skip = nameLen + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32)
    const local = zip.readUInt32LE(at + 42)
    if (zip.toString('utf8', at + 46, at + 46 + nameLen) === name) {
      const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28)
      const data = zip.subarray(start, start + size)
      return method === 8 ? inflateRawSync(data) : data
    }
    at += 46 + skip
  }
  throw new Error(`${name} is not in ${path}`)
}

const zip = process.argv[2]
if (!zip) {
  console.error('usage: node tools/selftest-editor-ref.mjs <morytools-self-test-*.zip>')
  process.exit(2)
}
const report = JSON.parse(unzipOne(zip, 'report.json').toString('utf8'))
if (report.os !== 'windows') {
  console.error(`the reference comes from Windows; this report is from ${report.os}`)
  process.exit(1)
}
const editor = report.frontend?.editor
if (!editor?.checks) {
  console.error('no Editor checks in the report: run the self-test from the window, not from the command line')
  process.exit(1)
}
const failed = editor.checks.filter((c) => !c.ok)
if (failed.length > 0) {
  console.error(`failed checks, not a reference: ${failed.map((c) => c.name).join(', ')}`)
  process.exit(1)
}
const ref = {}
for (const c of editor.checks) {
  const entry = {}
  if (c.thumb) entry.thumb = c.thumb
  if (c.stats) entry.stats = c.stats
  // A round trip keeps its numbers; the picture it saved is an entry of its own.
  if (c.thumb && / round trip$/.test(c.name)) {
    ref[c.name.replace(/ round trip$/, ' picture')] = { thumb: c.thumb }
    delete entry.thumb
  }
  if (Object.keys(entry).length > 0) ref[c.name] = entry
}
writeFileSync(new URL('../src/lib/selftest-editor-ref.json', import.meta.url), JSON.stringify(ref, null, 1) + '\n')
console.log(`${Object.keys(ref).length} references from ${report.version}, ${editor.checks.length} checks`)
