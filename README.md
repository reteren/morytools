# morytools

A pile of image and media tools for Windows in one app. Everything runs on your own computer and nothing gets uploaded anywhere.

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

The heavy parts like FFmpeg and the AI models are not in the installer. The app offers to download them the first time a tool needs them. If you'd rather it never goes online you can switch the network off in settings.

It speaks English, Русский, 中文, Français, Deutsch, Italiano, 日本語, Português and Español.

## Building it yourself

You need Rust, Node 20 or newer, Visual Studio Build Tools with the C++ workload and the WebView2 runtime.

```
npm install
npm run tauri dev
```

Tests are `cargo test --workspace` and `npm run check`. The installer comes from `node tools/build-installer.mjs`. How the code is laid out is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

GPL-3.0. Third party parts and their licenses are listed in [docs/THIRD-PARTY.md](docs/THIRD-PARTY.md). The photos in the GIFs are public domain pictures from Wikimedia Commons.
