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
| SK | Sketch / Skencil (старый Linux-редактор) | UniConvertor (sK1 project, GPL-3) — https://github.com/sk1project/uniconvertor | проверить |
| SK1 | sK1 | UniConvertor | проверить |
| FIG | XFig | `fig2dev` (transfig, свободная лицензия xfig) → SVG/PDF/EPS | проверить |
| CGM | Computer Graphics Metafile | LibreOffice Draw (импорт CGM) или UniConvertor | проверить |
| KWD | KWord (KOffice) | AbiWord CLI (`abiword --to=`) с плагином KWord | проверить |
| AW | Applix Words / AbiWord | AbiWord / LibreOffice | проверить |
| ABW | AbiWord | LibreOffice (libabw) / AbiWord | проверить |
| SXW | OpenOffice 1.x Writer | LibreOffice | ✓ |
| DBK | DocBook XML | pandoc (GPL-2) → DOCX/ODT/HTML | проверить |
| DJVU | DjVu | djvulibre `ddjvu` (GPL-2) → TIFF/PDF; Calibre тоже читает | проверить |
| LRF | Sony Reader | Calibre | ✓ по документации |
| TCR | Psion | Calibre | ✓ по документации |
| RB | Rocket eBook | Calibre | ✓ по документации |
| SNB | Shanda Bambook | Calibre | ✓ по документации |

## UI

- Кидаешь файлы → для каждого определяется вид (`MediaKind`) → показываются **только реально доступные** целевые форматы (матрица собирается из того, что умеют установленные движки).
- Нужный пакет не установлен → кнопка «Установить пакет (размер, лицензия)».
- Для каждой цели — свои параметры (качество JPG, fps GIF, страницы PDF, DPI рендера…).
- Пакетный режим: много файлов → один формат.
- Undo/redo нет (решение 16).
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
