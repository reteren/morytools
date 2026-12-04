# Сторонний код, программы и модели

Сводка для проверки лицензий. Сверить перед каждым релизом и перед открытием репозитория (Фаза 13). «Встроено» — линкуется в `morytools.exe`; «Пакет» — отдельная программа или файл, скачивается при первом использовании (D-003).

## Встроено (Rust / JS)

| Что | Для чего | Лицензия | Фаза |
|---|---|---|---|
| Tauri 2 + плагины dialog, opener, single-instance | приложение | MIT / Apache-2.0 | 0 |
| Svelte 5, Vite | UI | MIT | 0 |
| `tauri-plugin-updater` 2.14 (+ `minisign-verify` 0.3) | автообновления: манифест и проверка подписи | MIT / Apache-2.0; MIT | 13 |
| `image` | декодирование и кодирование картинок | MIT / Apache-2.0 | 0 |
| `arboard` | буфер обмена | MIT / Apache-2.0 | 0 |
| `drag` 2.1 (CrabNebula), только macOS | перетаскивание результата в Finder | MIT / Apache-2.0 | macOS |
| `serde`, `serde_json`, `thiserror`, `tracing` | инфраструктура | MIT / Apache-2.0 | 0 |
| `winreg` | меню Проводника | MIT | 4 |
| **`imagequant`** (libimagequant) | PNG-квантизация | **GPL-3.0** (или коммерческая) → D-002 | 3 |
| `oxipng` | PNG без потерь | MIT | 3 |
| `mozjpeg` / mozjpeg | JPEG | IJG / BSD-3 | 3 |
| `webp` / libwebp | WebP | BSD-3 | 3 |
| `webp-animation` 0.9 / `libwebp-sys2` 0.1 / libwebp | анимированный WebP | MIT / Apache-2.0; BSD-3 | 1 |
| `ravif` 0.13 / `rav1e` (через `image`) | запись AVIF (Converter) | BSD-3 / BSD-2 | 10 |
| `imageproc` | гомография (Texture Ripper) | MIT | 5 |
| `ort` / ONNX Runtime | нейросети | MIT / Apache-2.0 | 7 |
| `ico` 0.6 | ICO/CUR | MIT | 9 |
| `kamadak-exif` 0.6 | EXIF: чтение и пересборка (Metadata) | BSD-2 | 9 |
| `roxmltree` 0.21 | XMP (Metadata) | MIT / Apache-2.0 | 9 |
| `miniz_oxide` 0.8 | сжатые PNG-тексты и iCCP (Metadata) | MIT / Apache-2.0 / Zlib | 9 |
| `resvg` 0.49 (+ `usvg`, `tiny-skia`, `fontdb`) | SVG → растр (ICO Generator) | Apache-2.0 / MIT | 9 |
| `zip` 9 | favicon-набор, установка пакетов | MIT | 6, 9 |
| `vtracer` 0.6 | растр → SVG (трассировка) | MIT / Apache-2.0 | 10 |
| `ruzstd` 0.8, `tar` 0.4 | распаковка пакета conda-forge (Ghostscript) | MIT / Apache-2.0 | 10 |
| `djvu-rs` 0.43 (+ подкрейты `djvu-*`) | DjVu → страницы, PDF, текст | MIT | 10 |
| `image_dds` 0.7 (+ `intel_tex_2`, ISPC Texture Compressor) | DDS с BCn | MIT | 10 |
| `psd` 0.3 | чтение PSD (сведённая картинка) | MIT | 10 |
| `skrifa` 0.44 (+ `read-fonts`; уже был в сборке через `usvg`) | контуры и метрики TTF / OTF / WOFF для открытия шрифта в Font Maker | MIT / Apache-2.0 | 15 |
| Windows Imaging Component | чтение HEIC / AVIF кодеками Windows | часть Windows | 10 |
| ImageIO через `sips`, только macOS | чтение HEIC / AVIF на маке (`converter::decode_wic`) | часть macOS | macOS |
| `screencapture`, только macOS | снимок экрана в Color Picker | часть macOS | macOS |

## Пакеты (отдельные программы)

| Пакет | Что | Лицензия |
|---|---|---|
| `ffmpeg` | FFmpeg 8.0.1 + ffprobe — «essentials»-сборка gyan.dev (GitHub-релиз `GyanD/codexffmpeg` 8.0.1): NVENC, libx264, libx265, libvpx, libaom, LAME, Opus, Vorbis | **GPL-3.0** (`--enable-gpl --enable-version3`), совместимо с D-002; отдельный процесс (D-003). В пакете `LICENSE-FFmpeg.txt` и `README-FFmpeg-build.txt` со списком библиотек |
| `ffmpeg` (macOS) | FFmpeg 8.1.3 + ffprobe — переносимая GPL-сборка Jellyfin (`jellyfin/jellyfin-ffmpeg` v8.1.3-2): libx264, libx265, libvpx, SVT-AV1, VideoToolbox | **GPL-3.0** (текст кладём сами: в архиве его нет) |
| `realesrgan` | Real-ESRGAN-ncnn-vulkan — https://github.com/xinntao/Real-ESRGAN-ncnn-vulkan | MIT |
| `yt-dlp` | yt-dlp — официальный `yt-dlp.exe` (https://github.com/yt-dlp/yt-dlp/releases), первый раз 2026.11.23, дальше обновляется сам (D-087); Downloader | код **Unlicense**; собранный PyInstaller exe включает GPLv3+-компоненты и как целое распространяется под **GPL-3.0-or-later**, совместимо с D-002. `LICENSE-yt-dlp.txt`, `THIRD-PARTY-yt-dlp.txt` в пакете; отдельный процесс (D-003) |
| `deno` | Deno 2.9.8 — официальный zip (https://github.com/denoland/deno/releases/tag/v2.9.8); JavaScript для проверок YouTube в yt-dlp | **MIT**; `LICENSE-deno.txt` в пакете; отдельный процесс |
| `libreoffice` | LibreOffice 26.2.6 — официальный MSI The Document Foundation (https://downloadarchive.documentfoundation.org/libreoffice/old/26.2.6.3/), административная распаковка; документы, таблицы, презентации | **MPL-2.0** (часть компонентов LGPL-3 / Apache-2.0 и др.); `LICENSE-LibreOffice.txt`, `NOTICE-LibreOffice.txt` в пакете; отдельный процесс (D-003) |
| `inkscape` | Inkscape 1.4.4 — официальный x64 MSI (https://inkscape.org/release/inkscape-1.4.4/), административная распаковка; векторные форматы | **GPL-2.0-or-later**; `LICENSE-Inkscape.txt` в пакете; отдельный процесс (D-003) |
| `mupdf` (macOS) | MuPDF 1.28.5 `mutool` — наша сборка из исходников Artifex (`tools/build-mupdf-mac.sh`), с Tesseract | **AGPL-3.0**; `LICENSE-MuPDF.txt` в пакете; исходники — https://casper.mupdf.com/downloads/archive/mupdf-1.28.5-source.tar.gz |
| `libreoffice`, `calibre`, `inkscape`, `ghostscript` (macOS) | те же версии: официальные `.dmg` и conda-forge osx-arm64 | как на Windows |
| `realesrgan`, `yt-dlp`, `deno`, `pandoc` (macOS) | те же релизы, файлы для мака: `realesrgan-ncnn-vulkan-20220424-macos.zip`, `yt-dlp_macos`, `deno-aarch64-apple-darwin.zip`, `pandoc-3.12.1-arm64-macOS.zip` (`crates/mory-sidecar/src/sources_mac.rs`) | как на Windows; в `realesrgan` для мака нет `vcomp140.dll` |
| `ghostscript` | Ghostscript 10.08.0 — сборка conda-forge (https://anaconda.org/conda-forge/ghostscript), распаковка `.conda`; PostScript и EPS | **AGPL-3.0**; `LICENSE-Ghostscript.txt` в пакете; отдельный процесс (D-003) |
| `uniconvertor` | UniConvertor 2.0rc5 — официальный MSI «win64 headless» sK1 project (https://sk1project.net/uc2/), административная распаковка; SK, SK1, FIG, CGM | **AGPL-3.0**; `LICENSE-UniConvertor.rtf` в пакете; отдельный процесс (D-003) |
| `pandoc` | pandoc 3.12.1 — официальный zip (https://github.com/jgm/pandoc/releases/tag/3.12.1); DocBook | **GPL-2.0-or-later**; `LICENSE-pandoc.rtf`, `COPYRIGHT-pandoc.txt` в пакете; отдельный процесс (D-003) |
| `calibre` | Calibre 9.17.0 — официальный MSI Kovid Goyal (https://github.com/kovidgoyal/calibre/releases/tag/v9.17.0), административная распаковка; электронные книги | **GPL-3.0**; `LICENSE-Calibre.txt` в пакете; отдельный процесс (D-003) |
| `mupdf` | MuPDF 1.28.5 `mutool.exe` — Artifex (https://mupdf.com); Converter и весь PDF Editor, включая встроенный Tesseract для OCR (D-043) | **AGPL-3.0**; `LICENSE-MuPDF.txt` в пакете; отдельный процесс (D-003), с GPL-3 приложения совместимо |
| `ocr-<код>` | языки OCR — `*.traineddata` из tessdata_fast 4.1.0 (https://github.com/tesseract-ocr/tessdata_fast): eng, rus, ukr, deu, fra, spa, ita, por, pol, chi_sim, jpn, kor | **Apache-2.0**; `LICENSE-tessdata.txt` в пакете |
| `realesrgan` (модели) | realesrgan-x4plus, -anime, animevideov3 | BSD-3 |
| `realesrgan` (рантайм) | `vcomp140.dll` из того же архива — Microsoft Visual C++ OpenMP runtime | лицензия VC++ Redistributable |
| `onnxruntime` | ONNX Runtime 1.24.4 с DirectML — колесо `onnxruntime-directml` с PyPI (Microsoft) | MIT (+ ThirdPartyNotices из колеса) |
| `onnxruntime` (macOS) | ONNX Runtime 1.24.4 — колесо `onnxruntime` с PyPI (Microsoft), macOS 14+ | MIT (+ ThirdPartyNotices из колеса) |
| `onnxruntime` (DirectML) | `DirectML.dll` из того же колеса | лицензия Microsoft DirectML (распространяемый компонент) |
| `birefnet` | BiRefNet — https://github.com/ZhengPeng7/BiRefNet, ONNX от onnx-community (Hugging Face) | MIT |
| `sam2` | SAM 2 hiera-small — https://github.com/facebookresearch/sam2 (Meta), ONNX от vietanhdev (samexporter) | Apache-2.0 |
| `onnx-cuda` | CUDA / cuDNN для ONNX Runtime | NVIDIA EULA (проверить условия распространения) |
| `gifsicle` | оптимизация GIF | GPL-2.0 |
| `libreoffice` | документы | MPL-2.0 |
| `calibre` | электронные книги | GPL-3.0 |
| `inkscape` | вектор | GPL-2.0+ |
| `ghostscript` | PS/EPS, PDF/A | AGPL-3.0 |
| `mupdf` (`mutool`) | XPS → PDF | AGPL-3.0 |
| `uniconvertor` | SK, SK1, FIG, CGM | AGPL-3.0 |
| `pandoc` | DocBook | GPL-2.0+ |
| `exiftool` | полный доступ к метаданным | Artistic / GPL |
| `heif` (libheif) | чтение HEIC | LGPL-3.0 |

**hive** — https://github.com/reteren/hive, тот же автор, что и у morytools (перенос разрешён, как Repix в D-048). Модель тем дизайна Simple (D-072): `src/lib/theme/colors.ts` и `presets.ts` по `app/src/theme/colors.ts` и `presets.ts`; `ThemeEditor.svelte` и `ThemePreviewCard.svelte` по `AppearanceSettings.svelte` и `ThemePreviewCard.svelte`. Пять цветов приведены к morytools: вместо цвета сетки — рабочие области, вместо цвета иконок — цвет текста.

## Только как референс (код не копируется)

| Проект | Что смотрим | Лицензия |
|---|---|---|
| Rebuffer — https://github.com/reteren/Rebuffer | твой проект: темы, i18n, CI, буфер обмена, drag-out, установщик | MIT |
| Upscayl — https://github.com/upscayl/upscayl | принцип работы Upscale | AGPL-3.0 |
| libcaesium — https://github.com/Lymphatus/libcaesium | конвейер Compress | Apache-2.0 |
| Squoosh — https://github.com/GoogleChromeLabs/squoosh | UX сжатия | Apache-2.0 |
| pngquant — https://github.com/kornelski/pngquant | параметры квантизации | GPL-3.0 |
| rembg — https://github.com/danielgatis/rembg | конвейер удаления фона | MIT |
| free-tex-packer — https://github.com/odrek/free-tex-packer | Sprite Sheet | MIT |
| iloveimg.com / ilovepdf.com, ShoeBox, TexturePacker | UX | закрытые |

## Не используем

- **RMBG-2.0** (BRIA): некоммерческая лицензия.
- **upscayl-bin / upscayl-ncnn**: AGPL; оригинал под MIT делает то же (D-004).
- Сторонние модели апскейла (UltraSharp, Remacri…) в пакете: у многих CC BY-NC-SA. Их можно подключить через «свою папку моделей».
- **fig2dev, djvulibre, AbiWord** (были в плане 10f): для Windows нет сборок, которые ставятся без запуска установщика с правами администратора (или нет вовсе). FIG — через UniConvertor, DjVu — встроенный `djvu-rs`, AW / KWD — свои разборщики, ABW — LibreOffice (D-040).

Крейты Фазы 6: `zip` (MIT), `sha2` (MIT / Apache-2.0), `ureq` с `rustls` и `webpki-roots` (MIT / Apache-2.0 / ISC / MPL-2.0 для корней сертификатов) — всё совместимо с GPL-3.0. Пакет `realesrgan` ставится из оригинального архива `realesrgan-ncnn-vulkan-20220424-windows.zip` (релиз v0.2.5.0 репозитория xinntao/Real-ESRGAN); тексты лицензий MIT и BSD-3 кладутся в папку пакета при установке (`crates/mory-sidecar/licenses/`).

Фаза 7: крейты `ort` 2.0.0-rc.13 и `ort-sys` (MIT / Apache-2.0), `half` (MIT / Apache-2.0), `libloading` (ISC) — совместимы с GPL-3.0. ONNX Runtime в exe не линкуется: `onnxruntime.dll` грузится из пакета (D-026). Модель качается с исходного места (закреплённый коммит Hugging Face) и проверяется по SHA-256; в пакет кладётся текст MIT (BiRefNet), а из колеса ORT — его LICENSE и ThirdPartyNotices.

## Адаптированный код Фазы 14

**Regradient** — https://github.com/reteren/Regradient, **MIT**, автор reteren. С прямого разрешения автора адаптированы формула смещения середины, RGB/opacity LUT и перевод яркости в градиентную карту из `src/colormath.ts` и `src-tauri/src/gradient.rs` → `src/tools/editor/core/gradient.ts`; двухрядный редактор точек из `src/editor.ts` → `src/tools/editor/GradientEditor.svelte`; чтение дескрипторов `.grd` из `src-tauri/src/grd.rs` → `crates/mory-tools/src/editor/grd.rs` (запись `.grd` написана заново); восемь примеров `gradients/*.grd` → `crates/mory-tools/tests/data/grd/` (только для тестов). Для этих фрагментов выбран MIT; уведомление исходника:

```text
MIT License

Copyright (c) 2026 reteren

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

**PhotoCraft** — https://github.com/storytold/photocraft, **MIT OR Apache-2.0**.
С разрешения автора (D-057) адаптированы:
- обратные преобразования Twirl и Spherize из `crates/algo/src/distort.rs` → `crates/mory-tools/src/editor/filters.rs`;
- с 2.6.9 там же: Crystallize, Pointillize, Mezzotint, Fragment из `crates/algo/src/pixelate.rs`, Find Edges, Emboss,
  Solarize из `stylize.rs`, Diffuse, Tiles, Wind из `stylize2.rs` (переписаны под `RgbaImage` и полосы потоков;
  у Fragment настраивается сдвиг, у Wind — длина, у Mezzotint — сила смешивания);
- чтение и запись слоёв PSD, PackBits, перевод Lab из `crates/psd/src/{layer,compression,pixels,builder,tagged}.rs` и `crates/codecs/src/lab.rs` → `crates/mory-tools/src/editor/psd.rs`;
- сложение масок и волшебная палочка (с 2.7.10 — и расстояние цвета `ColorDistance::Spread`, кромка сглаживания, рост внутри выделения) из `crates/algo/src/selection.rs` → `src/tools/editor/core/mask.ts`;
- уточнение края для Auto-Enhance быстрого выделения (guided filter, smart radius, Smooth, Contrast) из `crates/algo/src/matting.rs` → `src/tools/editor/core/refine.ts`;
- тоновые кривые осветлителя/затемнителя и насыщенность губки из `crates/algo/src/retouch.rs` → `src/tools/editor/core/retouch.ts`;
- магнитное лассо из `crates/algo/src/magnetic.rs` → `src/tools/editor/core/magnetic.ts`;
- быстрое выделение (модель минимального разреза) из `crates/algo/src/segment/quick.rs` было в 2.5.3; с 2.5.4 `src/tools/editor/core/quickselect.ts` — своя модель (D-066), кода PhotoCraft в нём нет.
- порядок стадий Camera Raw, баланс белого, Contrast, Vibrance, полосы Color Mixer, виньетка, зерно и силы Clarity, Texture, Dehaze из `crates/gpu/src/camera_raw.wgsl` и `storytold/craft-libs` (`crates/develop/src/camera_raw`, MIT OR Apache-2.0) → `src/tools/editor/core/cameraraw.ts`.
- стили слоя (3.2.8, D-093): отрисовка всех эффектов (тени, свечения, обводка, наложения, глянец, тиснение с контуром и текстурой, порядок и Fill, Blend Interior Effects as Group, Transparency Shapes Layer) из `crates/compose/src/effects.rs` и `effects/{bevel,blur,composite,distance,paint}.rs`, модель эффектов из `crates/doc/src/effects.rs`, выборка узора из `crates/compose/src/pattern.rs`, кривая контура из `crates/compose/src/adjust/tone.rs`, раскладка градиента из `crates/compose/src/fill_layout.rs`, Blend If из `crates/doc/src/blend_if.rs` и `crates/compose/src/composite.rs`, кривые пресетов контура и значения по умолчанию из `crates/engine-core/src/layer_style.rs` → `crates/mory-tools/src/editor/style/` и `src/tools/editor/core/layerstyle.ts`. Без фигурных слоёв, цветовых режимов, гаммы текста и пула буферов; режимы наложения — свои (`psd.rs`).
Остальные фильтры, проект `.mtproj`, кисть, слои и рендер написаны самостоятельно.
Для этих фрагментов выбран MIT; исходное уведомление сохранено ниже.

```text
MIT License

Copyright (c) 2026 ArtCraft Team and the PhotoCraft contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
