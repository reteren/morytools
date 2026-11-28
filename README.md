# morytools

A local, all-in-one image and media toolkit for Windows: think iloveimg on your own machine. Compress, crop, stretch, convert, upscale and remove backgrounds without uploading anything.

> **Status: pre-alpha scaffold.** The architecture, the roadmap and the first tool (Crop & Stretch) are in place; nothing has been released yet. See [`ROADMAP.md`](ROADMAP.md).

## Tools

| Tool | What it does | Phase |
|---|---|---|
| **Crop & Stretch** | Crop images, GIFs and video; trim and change speed per track | 2 |
| **Compress** | Smaller files, same format: PNG palette quantisation, mozjpeg, FFmpeg | 3 · preview |
| **Explorer menu** | Right-click any file → morytools ▸ … | 4 |
| **Texture Ripper** | Cut flat textures out of photos at any angle (ShoeBox-style) | 5 |
| **Upscale** | AI upscaling with Real-ESRGAN, Upscayl-style | 6 |
| **Remove background** | Local background removal at full resolution (BiRefNet) | 7 |
| **ICO Generator · Metadata · Color Picker · Sprite Sheet** | Small focused tools | 9 |
| **Converter** | Images, video, audio, documents, e-books, vector | 10 |
| **PDF Editor** | Merge, split, organize, sign, protect, OCR | 11 |
| **Editor** | A small Photoshop | 14 |
| **Font Maker** | Draw letters, get a font | 15 |
| **Downloader** | Videos and sound from YouTube, TikTok, Instagram and Facebook links, through a yt-dlp that keeps itself up to date | 16 |

Each tool has a spec in [`docs/tools/`](docs/tools).

## Principles

- **Offline.** Files never leave the computer. The network is only used to download optional packs and updates, and can be switched off.
- **Results are staged.** Every result waits in a temp folder until you Save (Ctrl+S), Save as (Ctrl+Shift+S), Save all (Ctrl+Alt+S) or Copy (Ctrl+C).
- **Small installer.** Heavy engines (FFmpeg, AI models, LibreOffice, …) are separate packs, downloaded on first use.
- **Your language.** English, 中文, Français, Deutsch, Italiano, 日本語, Português, Русский and Español; the Explorer menu follows the choice.

## Stack

Tauri 2 · Rust · Svelte 5 · TypeScript. Shares themes, i18n and Windows plumbing with [Rebuffer](https://github.com/reteren/Rebuffer).

```
crates/mory-core      shared types: tools, jobs, errors, settings, naming, launch args
crates/mory-tools     the tools (pure functions, no UI)
crates/mory-sidecar   external programs with progress and cancel
crates/mory-shell     Explorer right-click menu
crates/mory-cli       morytools-cli
src-tauri/            the app
src/                  the UI
```

Details: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## Getting started

### Prerequisites

1. **Rust** via [rustup](https://rustup.rs/), stable, `x86_64-pc-windows-msvc`
2. **Visual Studio Build Tools 2022** with *Desktop development with C++*
3. **Node.js 20+** and npm
4. **WebView2 Runtime** (preinstalled on Windows 11)

### Run

```
npm install
npm run tauri dev
```

### Test

```
cargo test --workspace
npm run check
```

### CLI

```
cargo run -p mory-cli -- tools
cargo run -p mory-cli -- crop photo.png --half
cargo run -p mory-cli -- menu-preview image --all
```

### Build the installer

```
node tools/build-installer.mjs
```

Output: `target/dist/release/bundle/setup/morytools_<version>_x64-setup.exe`, the installer window in the app's own style (`crates/mory-setup`, page in `setup/`). It carries the NSIS setup that `npx tauri build --config src-tauri/tauri.release.conf.json` makes (`target/dist/release/bundle/nsis/`) and runs it silently; that NSIS setup still works on its own (`/S`, `/P`, `/NS`). The release config also builds the Windows 11 Explorer menu (an IExplorerCommand DLL and an unsigned package; needs the Windows SDK's `makeappx.exe`). The build is unsigned, so SmartScreen warns on first run.

## Docs

| | |
|---|---|
| [`AGENTS.md`](AGENTS.md) | instructions for the AI agent that writes the code — start here |
| [`docs/REQUIREMENTS.md`](docs/REQUIREMENTS.md) | what the author wants, in his words: the source of truth |
| [`ROADMAP.md`](ROADMAP.md) | phases and checklists |
| [`docs/UX.md`](docs/UX.md) | input, output, shortcuts, undo, settings — shared by every tool |
| [`docs/tools/`](docs/tools) | one spec per tool |
| [`docs/SHELL-INTEGRATION.md`](docs/SHELL-INTEGRATION.md) | Explorer right-click menu |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | how the code is organised |
| [`docs/DECISIONS.md`](docs/DECISIONS.md) | why things are the way they are |
| [`docs/THIRD-PARTY.md`](docs/THIRD-PARTY.md) | libraries, packs, models and their licenses |
| [`docs/IDEAS.md`](docs/IDEAS.md) | parked ideas |
| [`docs/KNOWN-ISSUES.md`](docs/KNOWN-ISSUES.md) | what is broken or unverified |

Planning docs are in Russian for now; README and code are in English.

## License

GPL-3.0-or-later, see [`LICENSE`](LICENSE) and [`docs/DECISIONS.md`](docs/DECISIONS.md) D-002. Third-party components: [`docs/THIRD-PARTY.md`](docs/THIRD-PARTY.md).
