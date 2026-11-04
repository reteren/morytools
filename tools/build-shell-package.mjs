// Builds the Windows 11 Explorer menu (Phase 12, stage B; D-052) for the
// installer: the IExplorerCommand DLL (crates/mory-shell-ext, release) and the
// unsigned package with external location that registers it, both into
// src-tauri/shell-package/out/, from where the release config bundles them
// next to morytools.exe (src-tauri/tauri.release.conf.json).
//
// Needs the Windows SDK's makeappx.exe (any 10.0.* version; MAKEAPPX overrides).
import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const pkgDir = join(root, 'src-tauri', 'shell-package')
const out = join(pkgDir, 'out')
const stage = join(out, 'package')

function makeappx() {
  if (process.env.MAKEAPPX) return process.env.MAKEAPPX
  const bin = 'C:/Program Files (x86)/Windows Kits/10/bin'
  const versions = existsSync(bin) ? readdirSync(bin).filter((v) => /^10\./.test(v)) : []
  versions.sort((a, b) => b.localeCompare(a, undefined, { numeric: true }))
  for (const v of versions) {
    const exe = join(bin, v, 'x64', 'makeappx.exe')
    if (existsSync(exe)) return exe
  }
  throw new Error('makeappx.exe not found: install the Windows SDK or set MAKEAPPX')
}

// 1. The DLL, in the same target folder cargo uses for everything else.
execFileSync('cargo', ['build', '--release', '-p', 'mory-shell-ext'], { cwd: root, stdio: 'inherit' })
const target = process.env.CARGO_TARGET_DIR ? resolve(root, process.env.CARGO_TARGET_DIR) : join(root, 'target')
rmSync(out, { recursive: true, force: true })
mkdirSync(stage, { recursive: true })
copyFileSync(join(target, 'release', 'morytools_shell.dll'), join(out, 'morytools_shell.dll'))

// 2. The package: the manifest with the app's version, and its logos.
const version = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).version
const manifest = readFileSync(join(pkgDir, 'AppxManifest.xml'), 'utf8').replaceAll('{VERSION}', `${version}.0`)
writeFileSync(join(stage, 'AppxManifest.xml'), manifest)
for (const logo of readdirSync(pkgDir).filter((f) => f.endsWith('.png'))) {
  copyFileSync(join(pkgDir, logo), join(stage, logo))
}
// /nv: the files the manifest names (exe, DLL) live in the external location.
execFileSync(makeappx(), ['pack', '/o', '/nv', '/d', stage, '/p', join(out, 'morytools-shell.msix')], {
  stdio: ['ignore', 'inherit', 'inherit'],
})
rmSync(stage, { recursive: true, force: true })
console.log(`shell package ${version}.0 → ${out}`)
