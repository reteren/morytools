<p align="center">
  <img src="docs/media/icon.png" width="128" alt="">
</p>

<h1 align="center">morytools</h1>

<p align="center">
  A pile of image and media tools for Windows and macOS in one app.<br>
  Everything runs on your own computer and nothing gets uploaded anywhere.
</p>

<p align="center">
  <img alt="version 1.0.6" src="https://img.shields.io/badge/version-1.0.6-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="license GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="Windows 10 | 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="macOS 13+ beta" src="https://img.shields.io/badge/macOS-13%2B%20beta-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="Rust Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="files stay on your computer" src="https://img.shields.io/badge/files-stay%20on%20your%20computer-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="tools 16" src="https://img.shields.io/badge/tools-16-f0c02a?style=flat-square&labelColor=0d1117">
  <img alt="interface 9 languages" src="https://img.shields.io/badge/interface-9%20languages-f0c02a?style=flat-square&labelColor=0d1117">
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#whats-inside">Tools</a> · <a href="#building-it-yourself">Build</a> · <a href="#license">License</a>
</p>

![morytools](docs/media/home.jpg)

## What's inside

There are 16 tools. Most of them are the plain useful kind like compress, crop, convert, metadata, PDF and a video downloader. These are the ones worth a look.

**Repix** turns any picture into clean pixel art. It cuts the background, snaps the picture to a real pixel grid, cuts down the colors and lets you fix pixels by hand.

![Repix](docs/media/repix.gif)

**Editor** is a small Photoshop. Layers, selections, brushes, text, adjustment layers, Camera Raw and a bunch of filters.

![Editor](docs/media/editor.gif)

**Remove background** cuts the subject out at full resolution. If it gets something wrong you paint over it with Keep or Remove and the brush picks up the whole object for you.

![Remove background](docs/media/removebg.gif)

**Upscale** makes small pictures bigger with Real-ESRGAN running on your graphics card.

![Upscale](docs/media/upscale.gif)

**Font Maker** lets you draw every letter over a stencil and gives you a real TTF you can install or send to someone.

![Font Maker](docs/media/fontmaker.gif)

**Text Styler** turns text into glitch, cursed, runic and a lot of other Unicode styles you can paste anywhere.

![Text Styler](docs/media/textstyler.gif)

## Install

Get the installer from [Releases](https://github.com/reteren/morytools/releases). The app keeps itself up to date.

### macOS (beta)

The Mac version needs Apple Silicon (M1 or newer) and macOS 13 or newer. It is in beta: everything is built and checked on GitHub's Mac machines, but few people have run it on a real Mac yet.

1. Open `morytools_<version>_aarch64.dmg` from [Releases](https://github.com/reteren/morytools/releases) and drag morytools into Applications.
2. Start it. macOS says it can't check the developer, because the app isn't signed with an Apple developer account. Press Done.
3. Open System Settings → Privacy & Security. Near the bottom there is a line about morytools: press Open Anyway and confirm.
4. Start morytools again. From now on it opens like any other app and updates itself.

If you'd rather use the Terminal, `xattr -dr com.apple.quarantine /Applications/morytools.app` does the same as steps 2 and 3.

A few things work differently on a Mac. There is no Explorer menu, Remove background runs on the CPU, and Compress encodes video on the CPU too, which is slower but gives smaller files. Settings → About → Run self-test makes a zip in Downloads with the results, which helps a lot if something is broken.

The heavy parts like FFmpeg and the AI models are not in the installer. The app offers to download them the first time a tool needs them. If you'd rather it never goes online you can switch the network off in settings.

It speaks English, Русский, 中文, Français, Deutsch, Italiano, 日本語, Português and Español.

## Building it yourself

You need Rust, Node 20 or newer, Visual Studio Build Tools with the C++ workload and the WebView2 runtime. On a Mac you need Rust, Node 20 or newer and the Xcode command line tools (`xcode-select --install`).

```
npm install
npm run tauri dev
```

Tests are `cargo test --workspace` and `npm run check`. The Windows installer comes from `node tools/build-installer.mjs`, the Mac `.dmg` from `npx tauri build --bundles app,dmg`. How the code is laid out is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

GPL-3.0. Third party parts and their licenses are listed in [docs/THIRD-PARTY.md](docs/THIRD-PARTY.md). The photos in the GIFs are public domain pictures from Wikimedia Commons.
