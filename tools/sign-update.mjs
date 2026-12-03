// Signs an installer for the updates and writes the manifest the app asks for
// (docs/UPDATES.md, D-100): beside the installer appear
//
//   morytools_<version>_x64-setup.exe.sig
//   latest.json
//
// For the Mac it signs morytools_<version>_aarch64.app.tar.gz (CI job `dmg`)
// the same way and adds it to the latest.json of that version beside it.
//
// build-installer.mjs calls it; by hand: node tools/sign-update.mjs <setup.exe | app.tar.gz>
//
// The private key lives outside the repository: ~/.tauri/morytools.key, or
// MORYTOOLS_UPDATE_KEY; its password, if it has one, in
// TAURI_SIGNING_PRIVATE_KEY_PASSWORD. Without the key nothing is signed.

import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'))

export const keyPath = () => process.env.MORYTOOLS_UPDATE_KEY ?? join(homedir(), '.tauri', 'morytools.key')

/** The key id inside a minisign file (public key or signature): algorithm (2 bytes), id (8), the rest. */
function keyId(base64File) {
  const line = Buffer.from(base64File.trim(), 'base64').toString('utf8').split(/\r?\n/)[1] ?? ''
  return Buffer.from(line, 'base64').subarray(2, 10).toString('hex')
}

/** Where the release's file is: next to the manifest, or in the release named after the version on GitHub. */
export function assetUrl(endpoint, version, name) {
  const latest = '/releases/latest/download/'
  return endpoint.includes(latest)
    ? `${endpoint.slice(0, endpoint.indexOf(latest))}/releases/download/${version}/${name}`
    : new URL(name, endpoint).href
}

/** Plain text for the update window: docs/release-notes/<version>.md, if the author wrote one. */
function notes(version) {
  const file = join(root, 'docs', 'release-notes', `${version}.md`)
  return existsSync(file) ? readFileSync(file, 'utf8').trim() : ''
}

/** Returns false when there is no key to sign with. */
export function signUpdate(setup, version, { pubkey = conf.plugins.updater.pubkey, endpoint = conf.plugins.updater.endpoints[0] } = {}) {
  const key = keyPath()
  if (!existsSync(key)) return false
  const cli = join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js')
  const password = process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? ''
  const r = spawnSync(process.execPath, [cli, 'signer', 'sign', '-f', key, '-p', password, '--app-version', version, setup], {
    cwd: root,
    stdio: ['ignore', 'ignore', 'inherit'],
  })
  if (r.status !== 0) throw new Error(`signing failed (${r.status})`)
  const signature = readFileSync(`${setup}.sig`, 'utf8').trim()
  // Installed copies trust the key in tauri.conf.json only: a signature by
  // another one would be refused by every one of them.
  if (keyId(signature) !== keyId(pubkey)) {
    throw new Error(`${key} is not the key of plugins.updater.pubkey in tauri.conf.json`)
  }
  const name = basename(setup)
  const mac = name.endsWith('.app.tar.gz')
  const file = join(dirname(setup), 'latest.json')
  const old = existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')) : {}
  const same = old.version === version ? old : {}
  const manifest = {
    ...same,
    version,
    notes: notes(version),
    pub_date: new Date().toISOString(),
    [mac ? 'sizeMac' : 'size']: statSync(setup).size,
    platforms: {
      ...same.platforms,
      [mac ? 'darwin-aarch64' : 'windows-x86_64']: { signature, url: assetUrl(endpoint, version, name) },
    },
  }
  writeFileSync(file, `${JSON.stringify(manifest, null, 2)}\n`)
  return true
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const setup = process.argv[2] && resolve(process.argv[2])
  if (!setup || !existsSync(setup)) {
    console.error('usage: node tools/sign-update.mjs <setup.exe | app.tar.gz>')
    process.exit(1)
  }
  if (!signUpdate(setup, conf.version)) {
    console.error(`no key: ${keyPath()}`)
    process.exit(1)
  }
  console.log(`signed: ${setup}.sig, latest.json`)
}
