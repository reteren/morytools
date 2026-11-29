// Builds the installer people run (D-091): the NSIS setup Tauri makes, then
// the page of the installer window (vite.setup.config.ts), then the window
// itself (crates/mory-setup) carrying both. The result is
//
//   target/dist/release/bundle/setup/morytools_<version>_x64-setup.exe
//
// and, with the author's key (tools/sign-update.mjs), its .sig and latest.json
// beside it: the three files of an update (docs/UPDATES.md).
//
// The NSIS setup it wraps stays in target/dist/release/bundle/nsis/ (the same
// installer without the window: it still works with /S, /P and /NS).
//
//   node tools/build-installer.mjs             everything
//   node tools/build-installer.mjs --wrap-only reuse the NSIS setup already built
//
// target/dist, not target/release: the author often keeps target\release\morytools.exe open.

import { spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

import { keyPath, signUpdate } from './sign-update.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const target = join(root, 'target', 'dist')
const version = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8')).version
const wrapOnly = process.argv.includes('--wrap-only')

// One command line through the shell (npx is a .cmd on Windows); none of the
// arguments here holds a space.
function run(cmd, args, env = {}) {
  const line = [cmd, ...args].join(' ')
  console.log(`\n> ${line}`)
  const r = spawnSync(line, { cwd: root, stdio: 'inherit', shell: true, env: { ...process.env, CARGO_TARGET_DIR: target, ...env } })
  if (r.status !== 0) {
    console.error(`failed: ${line} (${r.status})`)
    process.exit(r.status ?? 1)
  }
}

if (!wrapOnly) run('npx', ['tauri', 'build', '--config', 'src-tauri/tauri.release.conf.json'])

const payload = join(target, 'release', 'bundle', 'nsis', `morytools_${version}_x64-setup.exe`)
if (!existsSync(payload)) {
  console.error(`no NSIS setup for ${version}: ${payload}`)
  process.exit(1)
}

run('npx', ['vite', 'build', '--config', 'vite.setup.config.ts'])

// What the install writes, for the window's progress bar: the program and
// the files the bundle puts beside it (tauri.conf.json, tauri.release.conf.json).
const written = [
  join(target, 'release', 'morytools.exe'),
  join(root, 'src-tauri', 'icons', 'psd.ico'),
  join(root, 'src-tauri', 'shell-package', 'out', 'morytools_shell.dll'),
  join(root, 'src-tauri', 'shell-package', 'out', 'morytools-shell.msix'),
]
  .filter((f) => existsSync(f))
  .reduce((sum, f) => sum + statSync(f).size, 0)

run('cargo', ['build', '-p', 'mory-setup', '--release'], {
  MORY_SETUP_PAYLOAD: payload,
  MORY_SETUP_UI: join(root, 'target', 'setup-ui'),
  MORY_SETUP_SIZE: String(written),
})

const outDir = join(target, 'release', 'bundle', 'setup')
mkdirSync(outDir, { recursive: true })
const out = join(outDir, `morytools_${version}_x64-setup.exe`)
copyFileSync(join(target, 'release', 'morytools-setup.exe'), out)
const signed = signUpdate(out, version)
console.log(`\ninstaller: ${out} (${(statSync(out).size / 1048576).toFixed(1)} MB)`)
console.log(signed ? 'update: signed, latest.json is beside it' : `update: not signed, no key at ${keyPath()}`)
