# Converter

> Фаза: 10, делится на 10a–10f. Встроенное — на Rust, тяжёлое — пакетами (отдельные программы, скачиваются при первом использовании).

Конвертер «из формата в формат». Большая яма, поэтому делается уровнями. Устаревшие и редкие форматы **не вырезаны** (ты хотел всё как в списке), а вынесены в последний уровень 10f, чтобы не тормозить остальное.

## Решения

| # | Решение |
|---|---|
| Q10 | Конвертация **зависит от файла**: внутри категории и между похожими категориями (GIF ↔ видео, хотя GIF формально картинка; видео → аудио; картинки → PDF и т.п.) |
| Q11 | Тяжёлые движки — **пакетами**, которые скачиваются отдельно |
| 9 (идеи) | Все конвертации PDF ↔ Word / Excel / PowerPoint / JPG / HTML живут **здесь**, а не в PDF Editor |

## Уровни и движки

### 10a. Картинки — встроено (Rust)

| Формат | Чтение | Запись | Чем |
|---|---|---|---|
| PNG, JPG/JPEG, GIF, BMP, TIFF, TGA, WEBP, HDR, QOI | ✓ | ✓ | `image` |
| ICO, CUR | ✓ | ✓ | `ico` (MIT): несколько размеров, hotspot для CUR |
| DDS | ✓ | ✓ | чтение `image`; запись с BCn-сжатием `image_dds` (MIT) |
| AVIF | ✓ (пакет) | ✓ | запись `ravif` (BSD-3); для чтения нужен декодер AV1 (dav1d) → маленький пакет или кодек Windows |
| HEIC/HEIF | ✓ (пакет) | — | libheif (LGPL) как DLL в пакете, или WIC с «HEIF Image Extensions» из Microsoft Store |
| PSD | ✓ (сведённое) | — | `psd` (MIT): только итоговая картинка, без слоёв |
| SVG | ✓ (растеризация) | ✓ (2 режима) | чтение `resvg` (Apache-2.0/MIT); запись: «встроить растр в SVG» или **векторизация** `vtracer` (MIT) |
| PDF (как картинка) | ✓ (рендер страниц) | ✓ | PDFium (`pdfium-render`) — общий с PDF Editor |

### 10b. Медиа — пакет FFmpeg

- Видео ↔ видео: MP4, MKV, MOV, WEBM, AVI, WMV, FLV, M4V, MPG, TS, 3GP.
- Аудио ↔ аудио: MP3, WAV, FLAC, OGG, OPUS, M4A/AAC, WMA, AIFF.
- **GIF ↔ видео** (решение Q10): видео → GIF через `palettegen` + `paletteuse` (одна общая палитра, дизеринг на выбор), параметры fps, ширина, зацикливание; GIF → MP4/WEBM (`yuv420p`, чётные размеры) → в 10–50 раз меньше.
- Видео/GIF → **кадры** (PNG в папку или zip; каждый N-й кадр; диапазон) и кадры → GIF/видео.
- Видео → аудио (извлечь звук).
- Анимированный WebP ↔ GIF.

### 10c. Документы — пакет LibreOffice (headless)

`soffice --headless --convert-to <fmt> --outdir <dir> <file>` (MPL-2.0). Пакет большой (~350 МБ), поэтому скачивается отдельно.

| Формат | Чтение | Запись | Примечание |
|---|---|---|---|
| DOC, DOCX, DOCM, DOT, DOTX, ODT, RTF | ✓ | ✓ | LibreOffice Writer |
| XLS, XLSX, ODS / PPT, PPTX, ODP | ✓ | ✓ | для пар с PDF |
| SXW (OpenOffice 1.x) | ✓ | — | LibreOffice |
| XPS | ✓ | — | → PDF через MuPDF `mutool` (AGPL, отдельный exe в пакете) |
| HTML → PDF | ✓ | — | без пакетов: **WebView2 `PrintToPdf`**, который уже есть в Tauri |

**PDF → Word / Excel / PowerPoint** (из iLovePDF): самое сложное.
- PDF → DOCX: LibreOffice открывает PDF как рисунок, а не текст → плохо. Хороший вариант — `pdf2docx` (MIT, Python) во встроенном Python-пакете. Решаем в 10c, «проверить».
- PDF → XLSX: извлечение таблиц, `camelot` (MIT, Python). «Проверить».
- PDF → PPTX: каждая страница → картинка на слайде (так делает и большинство сервисов) — просто, можно своим кодом.
- PDF → JPG/PNG: PDFium. JPG → PDF: свой код (`lopdf` / PDFium).
- Word / Excel / PowerPoint → PDF: LibreOffice.

### 10d. Электронные книги — пакет Calibre

`ebook-convert in.ext out.ext` (GPL-3). Входные и выходные: **EPUB, MOBI, AZW3, FB2, PDB, PDF, DOCX, RTF, TXT** (+ LRF, TCR, RB, SNB — в 10f). Portable-сборка Calibre ~ 250 МБ.

### 10e. Вектор — пакет Inkscape (+ Ghostscript)

`inkscape in --export-type=… --export-filename=out` (GPL-2+).

| Формат | Чтение | Запись | Чем |
|---|---|---|---|
| SVG | ✓ | ✓ | Inkscape |
| PDF | ✓ | ✓ | Inkscape |
| AI | ✓ | — | Inkscape (AI 9+ — это PDF внутри; старые AI ≤ 8 — PostScript → Ghostscript) |
| EPS, PS | ✓ | ✓ | Ghostscript (AGPL, отдельный exe) + Inkscape |
| WMF, EMF | ✓ | ✓ | Inkscape |
| PLT (HPGL) | ✓ | ✓ | Inkscape (плоттерный формат) |

### 10f. Устаревшие и редкие форматы

Поддержать всё из исходного списка, но в последнюю очередь. «Проверить» означает, что движок указан по документации и надо убедиться на реальных файлах.

| Формат | Что это | Движок | Статус |
|---|---|---|---|
| SK | Sketch / Skencil (старый Linux-редактор) | UniConvertor 2.0rc5 (sK1 project, AGPL-3) | ✓ проверено (2 файла с GitHub) |
| SK1 | sK1 | UniConvertor | ✓ проверено (2 файла) |
| FIG | XFig | UniConvertor → PDF / PNG; → SVG, EPS, EMF… через PDF и Inkscape. `fig2dev` для Windows нет | ✓ частично: FIG → SVG / SK / SK1 / CGM напрямую падает внутри UniConvertor |
| CGM | Computer Graphics Metafile | UniConvertor (LibreOffice тоже открывает) | ✓ проверено (2 бинарных CGM из тестов LibreOffice); CGM → FIG не работает |
| KWD | KWord (KOffice) | свой разборщик `maindoc.xml` → HTML → LibreOffice. AbiWord для Windows давно не собирается | ✓ только на файле, собранном по формату KWord 1.3: настоящего KWD не нашлось |
| AW | Applix Words | свой разборщик → HTML → LibreOffice (LibreOffice открывает AW как простой текст с разметкой) | ✓ проверено (2 настоящих файла) |
| ABW | AbiWord | LibreOffice (libabw) | ✓ проверено (документация AbiWord, тест LibreOffice) |
| SXW | OpenOffice 1.x Writer | LibreOffice | ✓ проверено (тестовый файл LibreOffice 2002 г.) |
| DBK | DocBook XML | pandoc 3.12.1 (GPL-2+) → DOCX / ODT / HTML / EPUB / RTF / TXT, PDF через DOCX и LibreOffice; DOCX / ODT / HTML / EPUB → DBK | ✓ проверено (YAML spec errata) |
| DJVU | DjVu | встроенный `djvu-rs` (MIT) → PDF (с текстовым слоем), PNG / JPG страниц, TXT. djvulibre для Windows — только установщик с правами администратора | ✓ проверено (спецификация DjVu 71 стр., книга-раскраска 62 стр.) |
| LRF | Sony Reader | Calibre | ✓ в обе стороны (файл, сделанный Calibre) |
| TCR | Psion | Calibre | ✓ в обе стороны (файл, сделанный Calibre) |
| RB | Rocket eBook | Calibre | ✓ в обе стороны (файл, сделанный Calibre) |
| SNB | Shanda Bambook | Calibre | ✓ проверено (настоящий SNB) |

## UI

- Кидаешь файлы → для каждого определяется вид (`MediaKind`) → показываются **только реально доступные** целевые форматы (матрица собирается из того, что умеют установленные движки).
- Нужный пакет не установлен → кнопка «Установить пакет (размер, лицензия)».
- Для каждой цели — свои параметры (качество JPG, fps GIF, страницы PDF, DPI рендера…).
- Пакетный режим: много файлов → один формат.
- Undo/redo нет (Q16).
- В меню Проводника: «Convert to ▸ PNG · JPG · WEBP · … · Other…».

## Архитектура

```rust
trait Engine {
    fn id(&self) -> &str;                       // "builtin-image", "ffmpeg", "libreoffice", ...
    fn pack(&self) -> Option<&str>;             // какой пакет нужен
    fn pairs(&self) -> &[(Format, Format)];     // что во что умеет
    fn convert(&self, input, output, opts, ctx) -> MoryResult<()>;
}
```

Маршрутизатор выбирает движок для пары (вход, выход); если прямой пары нет, ищет цепочку через промежуточный формат (например, DJVU → PDF → DOCX). Цепочки больше двух шагов не строим.

## Как сделано: 10a (0.4.0)

- `mory-tools/src/converter/`: `READ` / `WRITE` и `targets(ext)` — всё, что пишется, кроме своего формата (JPEG = JPG, TIF = TIFF). Окно берёт список целей из Rust (`convert_targets`, `convert_formats`), поэтому показывает только реальные пары. Движков пока один (встроенный), поэтому трейта `Engine` и маршрутизатора ещё нет — они появятся с 10b, когда движков станет два (D-035).
- **Чтение:** `image` (PNG, JPEG, GIF, BMP, TIFF, TGA, WebP, HDR, QOI; EXIF-ориентация применяется), `image_dds` (DDS, включая BC1–BC7), `psd` (сведённая картинка), `resvg` (SVG, «размер × N», до 16384 px), `ico` (самый большой размер ICO / CUR), **WIC** — HEIC / HEIF и AVIF кодеками Windows («HEIF Image Extensions», «AV1 Video Extension» из Microsoft Store). Нет кодека → ошибка `codecMissing` с подсказкой, что поставить.
- **Запись:** PNG (8/16 бит, float → 16), JPEG (качество, фон под прозрачностью), WebP (lossy с качеством или lossless — libwebp, как в Compress), AVIF (`ravif`, качество и скорость; без NASM), GIF (один кадр), BMP, TIFF (Deflate, как в Compress), TGA, QOI, HDR (фон под прозрачностью), ICO (набор Windows 16–256 через ICO Generator), CUR (16–128, hotspot слева сверху), DDS (`image_dds`: BC7 / BC3 / BC1 / RGBA, мипмапы).
- Метаданные не переносятся (Q2), а не-sRGB ICC-профиль сохраняется там, где кодировщик его принимает (PNG, JPEG).
- Анимации (GIF, анимированный WebP) превращаются в первый кадр; анимация ↔ анимация и видео — в 10b.
- Окно: список файлов, кнопки форматов **только выбранного файла** (картинке не предлагаются звуковые форматы, звуку — картиночные, даже если в списке лежат файлы другого вида; при выборе файла, который не умеет текущий формат, формат переключается на его первый; автор, 2026-11-01), параметры только для выбранной цели, «Convert all» пропускает файлы, уже записанные в целевом формате. Переключатель «Original / Result» показывает картинку, если WebView умеет её показать (PNG, JPEG, WebP, AVIF, GIF, BMP, ICO, SVG); для остальных — карточка формата.
- ICO из большого фото: исходник сначала один раз уменьшается до 4× самого большого размера (было 42 с на 18 Мп в debug, стало 4,7 с) — это ускорило и ICO Generator.
- Меню Проводника: «Convert to ▸ PNG · JPG · WEBP · AVIF · ICO · Other…» на картинках, «PNG · JPG» на GIF, «PNG» на SVG. Быстрое действие пишет `<name>_converted.<ext>` с параметрами по умолчанию.
- CLI: `morytools-cli convert <input> <format> [--quality N] [--lossless] [--speed N] [--dds bc1|bc3|bc7|rgba] [--no-mips] [--svg-scale N] [-o out]`.
- Не сделано в 10a: запись SVG (встроить растр / `vtracer`) и PDF как картинка (PDFium) — PDFium приходит с 10c / Фазой 11, SVG-запись — в 10e вместе с вектором.

## Как сделано: 10b (0.4.1)

- **Движки и маршрутизатор** (`converter/mod.rs`): трейт `Engine { id, pack, targets(ext) }`, список `ENGINES` в порядке предпочтения — `animation` (Rust), `ffmpeg` (пакет), `Images` (10a). `targets(ext)` собирает цели всех движков, каждая — с пакетом, который нужен (`{format, pack}`), в порядке `formats()` (группы `image` / `video` / `audio` / `frames`). `run` отдаёт пару первому движку, который её делает; анимационный — только если файл правда двигается (или цель — кадры), иначе GIF → WebP идёт как картинка. Цепочек через промежуточный формат пока нет: всё 10b делается за один шаг (кадры WebP / zip уходят в FFmpeg через список concat).
- **Видео** (`converter/ffmpeg.rs`): входы MP4, MKV, MOV, WEBM, AVI, WMV, FLV, M4V, MPG, TS, 3GP; выходы те же (MPEG → MPG). Если контейнер принимает кодеки источника — потоки копируются (MKV — всегда, MP4/MOV — H.264/HEVC/AV1/VP9/MPEG-4 + AAC/MP3/Opus/FLAC…, WebM — VP8/VP9/AV1 + Opus/Vorbis, TS, FLV, 3GP); галочка «Copy streams…» это выключает. Иначе видео кодируется как в Compress: H.264 (NVENC с откатом на CPU; WebM — VP9 на CPU) с ползунком «качество», WMV — WMV2 + WMA, MPG — MPEG-2 + MP2; стороны округляются до чётных. Звук — кодеком контейнера (AAC, Opus, MP3 для AVI…), битрейт 96–320.
- **Звук**: входы MP3, WAV, FLAC, OGG, OPUS, M4A, AAC, WMA, AIFF; выходы MP3, M4A, AAC, OGG, OPUS, FLAC, WAV (16 бит), AIFF, WMA. Видео → звук: первая дорожка, копия, если кодек совпадает (AAC → M4A), иначе перекодирование.
- **GIF из видео**: `fps`, ширина (по умолчанию 480, 0 = как есть), одна палитра на весь ролик (`palettegen stats_mode=diff` + `paletteuse` с выбором дизеринга: Sierra / Bayer / Floyd–Steinberg / нет), зацикливание. **WebP из видео**: кадры FFmpeg с теми же fps и шириной → анимированный WebP (libwebp, lossy с качеством или lossless).
- **Кадры**: видео → zip PNG через FFmpeg (`select` каждого N-го), GIF / WebP → zip в Rust; zip кадров → GIF / WebP (Rust) или видео (FFmpeg) с заданной частотой, кадры в естественном порядке имён (frame2 до frame10).
- **GIF / анимированный WebP / zip → видео**: кадры ставятся на общий холст с чётными сторонами, список concat с длительностью каждого кадра (переменная частота сохраняется), H.264 / VP9 и т. д. GIF ↔ WebP — в Rust покадрово с задержками; кадры 0–10 мс показываются как 100 мс, как в браузерах.
- **Диапазон** «From / Until» (м:сс) для видео, звука и анимаций: `-ss` до `-i` и `-t` после; при обрезке потоки не копируются (кадры по ключевым кадрам были бы неточными).
- Окно: форматы группами (Pictures / Video / Audio / Frames), параметры только для выбранной цели и вида входа, карточка «установить FFmpeg», если цели нужен пакет; результат — видео в проигрывателе (MP4, M4V, WebM, MOV), звук в плеере. Меню Проводника: на видео «Convert to ▸ MP4 · WEBM · GIF · MP3», на звуке «MP3 · WAV · FLAC · OGG», на GIF «MP4 · WEBM · WEBP · PNG»; без пакета FFmpeg пункт на видео и звуке не появляется.
- CLI: `morytools-cli convert <input> <format> … [--video-quality N] [--audio-kbps N] [--fps N] [--width N] [--every N] [--start ms] [--end ms] [--reencode] [--once] [--cpu]`.

## Как сделано: 10c (0.4.2)

- **Пакет `libreoffice`** — LibreOffice 26.2.6 (ветка «still», MPL-2.0) из архива TDF по постоянной ссылке: MSI 373 МБ, ставится административной установкой `msiexec /a` (без прав администратора, ничего не регистрирует в системе) в `packs\libreoffice\` — `program`, `share`, `presets`, шрифты LibreOffice в `share\fonts\truetype`, VC runtime рядом с `soffice.bin`; справка, readme и копия MSI не берутся. На диске ≈ 1,5 ГБ, 14 тыс. файлов, установка ≈ 40 с. Download — только при «Разрешить сеть», иначе «Установить из файла…» с тем же MSI (узнаётся по SHA-256).
- **Пакет `mupdf`** — MuPDF 1.28.5 (AGPL-3, отдельная программа — D-003): из архива Artifex берётся только `mutool.exe` и `COPYING` (46 МБ).
- **Движки** (`converter/office.rs`, `converter/mupdf.rs`), порядок: анимация → FFmpeg → MuPDF → LibreOffice → картинки.
  - LibreOffice, headless, `--convert-to <фильтр>` с явными фильтрами (CSV — UTF-8 с запятыми): текст DOC, DOCX, DOCM, DOT, DOTX, ODT, RTF, TXT, HTML, SXW → PDF, DOCX, ODT, RTF, DOC, TXT, HTML; таблицы XLS, XLSX, XLSM, ODS, CSV → PDF, XLSX, ODS, XLS, CSV (CSV — первый лист); презентации PPT, PPTX, PPS, PPSX, ODP → PDF, PPTX, ODP, PPT; PDF → DOCX / ODT (`writer_pdf_import`) и PPTX / ODP (`impress_pdf_import`, страница = слайд). Свой профиль во временной папке (открытый у пользователя LibreOffice не мешает), конвертации по одной; файл копируется в рабочую папку под простым именем.
  - MuPDF `mutool convert`: PDF → PNG / JPG (страницы, DPI 36–600, по умолчанию 150), HTML, TXT; XPS / OXPS → PDF, PNG, JPG; PNG, JPG, BMP, GIF, TIFF → PDF. Одна страница — одна картинка, больше — zip `имя_001.png…` (у результата тогда расширение `.zip`).
- **Цепочки в два шага** (`CHAINS`): через PDF только к PNG / JPG (DOCX, XLSX, PPTX → картинки страниц: LibreOffice + MuPDF), через PNG только к PDF (WebP, AVIF, HEIC, PSD, SVG … → PDF). Видео в цепочки не входит. Цель в списке несёт все пакеты маршрута (`packs`).
- Окно: группы «Documents / Spreadsheets / Presentations», карточка установки на каждый недостающий пакет цели, DPI для страниц, PDF / HTML / TXT показываются встроенным просмотрщиком WebView2 (в CSP добавлен `frame-src` для asset-протокола). Меню Проводника: на PDF «Convert to ▸ DOCX · PPTX · JPG · PNG», на документах «PDF · DOCX · ODT»; пункт есть, только если для этого файла установлены нужные пакеты.
- Отмена убивает всё дерево процессов (`taskkill /T`): `soffice.com` запускает `soffice.bin`, который иначе остался бы и держал профиль.
- CLI: `morytools-cli convert <input> <format> [--dpi N] …`; `morytools-cli pack download|install libreoffice|mupdf`.

## Как сделано: 10d (0.4.3)

- **Пакет `calibre`** — Calibre 9.17.0 (GPL-3), официальный 64-битный MSI из GitHub-релиза Kovid Goyal (240 МБ), ставится так же, как LibreOffice: `msiexec /a`, без прав администратора. В пакет — вся папка программы (`ebook-convert.exe`, маленькие запускалки, которые он зовёт как рабочие процессы, и `app\`), `LICENSE-Calibre.txt`. На диске ≈ 670 МБ, 1 357 файлов, установка ≈ 8 с.
- **Движок** `converter/calibre.rs`: `ebook-convert вход.ext выход.ext`. EPUB, MOBI, AZW3 (и AZW), FB2, PDB → друг в друга и в PDF, DOCX, RTF, TXT; DOCX, RTF, TXT, PDF, ODT, HTML → EPUB, MOBI, AZW3, FB2, PDB. Документ в документ (DOCX → PDF) по-прежнему делает LibreOffice: Calibre стоит после него в `ENGINES`. Страницы книги картинками — цепочкой через PDF (Calibre + MuPDF).
- Свои настройки Calibre (`CALIBRE_CONFIG_DIRECTORY` во временной папке): установленный у пользователя Calibre не трогается. Прогресс — по строкам `34% …` из вывода. Файл копируется в рабочую папку под простым именем. В `runner` добавлен `run_env` (переменные окружения для программы).
- Окно: группа «E-books», карточка пакета Calibre. Меню Проводника на книгах: «Convert to ▸ EPUB · PDF · MOBI · AZW3» (когда пакет стоит).
- LRF, TCR, RB, SNB добавлены в 10f (см. ниже).

## Как сделано: 10e (0.4.4)

- **Пакет `inkscape`** — Inkscape 1.4.4 (GPL-2+), официальный MSI x64 (170 МБ), административная распаковка, как у LibreOffice и Calibre; на диске ≈ 665 МБ. Внимание: на сервере Inkscape файл `…-x64.signed.msi` на самом деле ARM64-сборка, x64 — `…-x64.signed_xMx7DJV.msi` (выяснено по заголовку PE).
- **Пакет `ghostscript`** — Ghostscript 10.08.0 (AGPL-3) из conda-forge: Artifex выкладывает только NSIS-установщики, их без запуска (и прав администратора) не распаковать. `.conda` — zip с tar + zstd, распаковывается своим кодом (`ruzstd`, `tar`, новый вид пакета `Layout::Conda`); в пакет — `bin\gswin64c.exe`, `gsdll64.dll` и ресурсы (`Init`, `Font`, `CMap`…) рядом, как в пакете; 41 МБ. Зависит только от VC runtime.
- **Движки** (`converter/vector.rs`): Ghostscript — EPS, PS → PDF и PNG (страницы как у MuPDF: одна — картинка, много — zip); Inkscape — SVG, PDF (первая страница), AI, EMF, WMF, PLT / HPGL → SVG, PDF, PNG, EMF, WMF, EPS, PS, PLT. AI с PDF внутри (Illustrator 9+) открывается как PDF, старый PostScript-AI идёт сначала через Ghostscript. EPS / PS → SVG, EMF, WMF, PLT — цепочкой через PDF (Ghostscript + Inkscape). PNG по умолчанию из SVG — встроенный `resvg` (мгновенно), Inkscape — для EMF / WMF / PLT → PNG.
- **PLT / HPGL** читается своим разборщиком (`converter/hpgl.rs`: IN, SP, PU, PD, PA, PR; 40 единиц на мм, ось Y вверх, перья — цвета): импорт HPGL в Inkscape 1.4.4 для Windows сломан (нет модуля `pyparsing`). Запись PLT — экспорт Inkscape `hpgl` с переименованием.
- **Картинки → SVG** (без пакетов): «встроить» (PNG внутри SVG, точь-в-точь) или «векторизовать» (`vtracer`, пресет Poster, до 16 Мп) — закрывает «запись SVG» из 10a.
- Inkscape работает со своим каталогом настроек во временной папке (`INKSCAPE_PROFILE_DIR`). Запуск Inkscape ≈ 2–3 с на файл.
- Окно: группа «Vector», выбор «Embed / Trace» для SVG из картинки. Меню Проводника на векторе: «Convert to ▸ PNG · SVG · PDF».

## Как сделано: 10f (0.4.5)

- **Пакет `uniconvertor`** — UniConvertor 2.0rc5 (sK1 project, **AGPL-3**), официальный MSI «win64 headless» (29 МБ), административная распаковка; внутри свой Python 2.7, ImageMagick и Cairo; на диске 69 МБ. Движок `converter/uniconv.rs`: SK, SK1, CGM → PDF, PNG, SVG и друг в друга; FIG → PDF, PNG; SVG, WMF, PLT → SK, SK1, FIG, CGM. Не предлагаются пары, которые на настоящих файлах падают внутри UniConvertor: FIG → SVG / SK / SK1 / CGM (FIG → SVG идёт цепочкой через PDF и Inkscape) и CGM → FIG. Настройки и журнал UniConvertor пишет в домашнюю папку — ему подставляется своя (`USERPROFILE` / `HOME` во временной папке). PNG — в DPI из настроек (масштаб от 72 точек на дюйм). 0,3 с на файл.
- **Пакет `pandoc`** — pandoc 3.12.1 (**GPL-2+**), официальный zip (42 МБ, на диске 225 МБ), в пакете только `pandoc.exe` и лицензии. Движок `converter/pandoc.rs`: DBK → DOCX, ODT, HTML, EPUB, RTF, TXT (0,1–0,4 с) и DOCX, ODT, HTML, EPUB → DBK (DocBook 4). DBK → PDF — цепочкой через DOCX и LibreOffice (новая цепочка `docx → pdf`). LibreOffice DocBook тоже открывает, но сливает разделы в один абзац.
- **DjVu встроен** (`converter/djvu.rs`, крейт `djvu-rs` 0.43, MIT, написан по спецификации DjVu без кода djvulibre): PDF (картинки страниц + невидимый текст для поиска + оглавление, через движок крейта), PNG / JPG страниц в DPI из настроек (одна страница — картинка, много — zip, как у MuPDF), TXT из текстового слоя. Только «связанные» (bundled) DjVu; DjVu из нескольких файлов не читается. Цепочки от DjVu запрещены: скан в SVG / EMF бессмыслен.
- **ABW, SXW** — LibreOffice как есть (добавлены в список Writer).
- **AW (Applix Words), KWD (KWord 1.x)** — свои разборщики (`converter/wordproc.rs`) в HTML, дальше LibreOffice (DOCX, ODT, PDF, RTF, DOC, TXT; HTML — сразу). AW: прогоны `<T>`, абзацы `<P>` со стилями (заголовки `h1`…, код), байты `^xx`, продолжение строк после `\`, у полей берётся значение, не код. KWD: `maindoc.xml` из zip (KWord 1.2+), tar.gz (1.0–1.1) или голый XML; текст основной рамки, жирный / курсив / подчёркнутый по `FORMAT`, заголовки по стилю «Head N». Колонтитулы, таблицы, картинки и раскладка страницы не переносятся.
- **LRF, TCR, RB, SNB** — Calibre в обе стороны (добавлены в список книг).
- **Окно**: новые цели в группах «Documents» (DBK), «E-books» (LRF, TCR, RB, SNB), «Vector» (CGM, SK, SK1, FIG); карточки пакетов UniConvertor и pandoc.

## Как сделано: матрица из движков (0.5.6)

- **Одна матрица на всё приложение** — `converter::targets(ext)`: что делают движки из `ENGINES` напрямую, плюс цепочки из `CHAINS`, у каждой цели — нужные пакеты. Из неё берут цели окно (`convert_targets`), CLI и теперь **меню Проводника**.
- **Меню Проводника**: короткий список «Convert to ▸» по виду файла (`mory_shell::convert_targets`: PNG · JPG · WEBP · AVIF · ICO для картинок и т. д.) только задаёт порядок и выбор; на каждом расширении остаются цели, которые `targets(ext)` реально даёт и чьи пакеты установлены. Раньше на DjVu предлагались DOCX / ODT (такой пары нет), на PNG — PNG, на DOCX — DOCX. Меню переписывается при смене пакетов, как и раньше.
- **Тест** `every_offered_pair_has_a_route_with_those_packs`: для каждого известного расширения и каждой цели из `targets` у `run` есть маршрут, и пакеты маршрута совпадают с теми, что окно просит поставить (больше 500 пар).
- `morytools-cli menu-preview <ext>` (например, `djvu`) печатает меню для одного расширения с реальными парами и учётом установленных пакетов; `--all` — как будто стоят все пакеты.
- По-прежнему не сделано: PDF → Excel (D-037).

## Качество картинок (0.5.7)

- По просьбе автора (2026-10-29) у JPG, WebP и AVIF нет ползунка качества: картинки всегда пишутся с качеством 100 (окно, быстрые действия Проводника, CLI без `--quality`). Остались переключатель WebP lossless и скорость AVIF. Строки-описания форматов над настройками убраны.