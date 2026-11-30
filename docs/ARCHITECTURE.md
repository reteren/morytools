# Архитектура

## Схема

```
┌──────────────────────────── morytools.exe ────────────────────────────┐
│  WebView2: Svelte 5 (src/)                                            │
│    App ─ Home (сетка) ─ ToolPage ─ <Tool>.svelte ─ Settings           │
│    lib/ipc.ts  ◀── единственная точка вызова команд Rust              │
│         │ invoke (пути, параметры)         ▲ события job://progress   │
│         ▼                                  │         launch://request │
│  src-tauri (Rust): commands.rs · state.rs · staging.rs · lib.rs      │
│         │                                                             │
│         ▼                                                             │
│  mory-tools ── crop_stretch, compress, …          (чистые функции)   │
│  mory-sidecar ── запуск FFmpeg / Real-ESRGAN / …, прогресс, отмена   │
│  mory-shell ── меню Проводника                                        │
│  mory-core ── ToolId, MediaKind, JobContext, MoryError, Settings,     │
│               naming, launch                                          │
└───────────────────────────────────────────────────────────────────────┘
        │ дочерние процессы                    │ HKCU реестр
        ▼                                      ▼
 %LOCALAPPDATA%\morytools\packs\…        Проводник: ПКМ ▸ morytools
```

`mory-cli` (`morytools-cli.exe`) использует те же крейты без окна: для тестов, скриптов и отладки.

## Крейты

| Крейт | Что внутри | Зависит от |
|---|---|---|
| `crates/mory-core` | Общие типы. Ничего не знает про Tauri, окна и пиксели | serde, thiserror |
| `crates/mory-tools` | Сами тулы: модуль на тул, функция `run(input, output, &params, &ctx)` | core, image |
| `crates/mory-sidecar` | Внешние программы: запуск, построчный разбор вывода в прогресс, убийство процесса при отмене, поиск exe в пакетах | core |
| `crates/mory-shell` | Меню Проводника как данные + запись в реестр (только Windows) | core, winreg |
| `crates/mory-cli` | `morytools-cli tools / crop / menu-preview` | core, tools, shell |
| `crates/mory-mcp` | `morytools.exe mcp`: MCP-сервер по stdio и Configure агентов (D-074) | core, tools, sidecar |
| `src-tauri` | Окно, команды, staging, single instance, обработка `--register-shell` | всё выше + tauri |

Правило: **пиксели обрабатываются только в `mory-tools`.** `src-tauri` — тонкая прослойка, которая принимает пути, запускает задачу и возвращает путь к результату.

## Поток данных

```
вход: drop / Ctrl+V / Ctrl+O / ПКМ в Проводнике / аргументы
   │  probe_files → FileInfo { path, kind, bytes, width, height }
   ▼
тул (UI) → invoke('<tool>_<action>', { jobId, input, params })
   │  run_job: CancelToken + прогресс → spawn_blocking → mory_tools::<tool>::run
   ▼
результат в staging:  %TEMP%\morytools\session-<pid>\0007-photo.png
   │  превью через asset protocol (без байтов по IPC), сравнение, Ctrl+C
   ▼
Save / Save as / Save all → копия в папку выгрузки по шаблону имени
```

- **Staging** очищается при выходе; остатки после падения удаляются при следующем запуске (`staging.rs`).
- Каждый результат — новый файл, поэтому undo результата ничего не стоит.

## Как добавить тул (рецепт)

1. `crates/mory-tools/src/<tool>.rs`: `Params` (serde, camelCase), `run(...) -> MoryResult<Outcome>`, тесты.
2. `crates/mory-tools/src/lib.rs`: `pub mod <tool>;` и статус `Preview` в `registry()`.
3. `src-tauri/src/commands.rs`: команда через `run_job(...)`, регистрация в `lib.rs` (`generate_handler!`).
4. `src/lib/ipc.ts` + `src/lib/types.ts`: обёртка и типы (имена совпадают с Rust).
5. `src/tools/<tool>/<Name>Tool.svelte` + строка в `src/lib/tools/loaders.ts` (тул грузится отдельным чанком, D-068).
6. Тексты в `src/lib/i18n/locales/en.json`.
7. Если нужен в ПКМ — подпункты в `crates/mory-shell/src/lib.rs` (`build_menu`) + тест.
8. Галочки в `ROADMAP.md`.

Образец — Crop & Stretch: `crop_stretch.rs` → `crop_stretch` → `CropStretchTool.svelte`.

## IPC

- **Никаких байтов картинок через IPC.** Только пути. Превью WebView грузит сам через `asset:` (`convertFileSrc`). Это самая частая причина тормозов в Tauri-приложениях.
- Всё тяжелее чтения настроек выполняется в `spawn_blocking` (`run_job`), UI никогда не замирает.
- Ошибки — `MoryError`, по IPC уходят как `{ code, message }`. UI переводит по `code`.
- События: `job://progress { jobId, fraction }`, `launch://request LaunchRequest`. Имена продублированы в `src-tauri/src/lib.rs::events` и `src/lib/types.ts::EVENTS`.
- `asset`-scope открыт на `**`, потому что пользователь может открыть файл откуда угодно. Это локальное приложение без удалённого контента, CSP запрещает внешние источники (D-010).

## Задачи, прогресс, отмена

`JobContext` (`mory-core/src/job.rs`): тул вызывает `ctx.progress(0.0..1.0)` и `ctx.check()?` между единицами работы (кадр, тайл, файл). Для внешних программ `mory_sidecar::run` сам переводит строки вывода в прогресс (парсеры для `"12.50%"` и `out_time_us=`) и убивает процесс при отмене. Фронтенд отменяет через `cancel_job(jobId)`.

Пакетная очередь (Фаза 12, D-051) строится поверх того же. Каждый файл получает полосу (`mory_tools::batch::lane`): `cpu`, `gpu`, `model`, `media`, `single`; размеры полос на этой машине — `mory_core::batch::capacities()`. Полосы идут одновременно, в полосе — не больше её размера.

- Быстрые действия Проводника: `mory_core::batch::run_lanes` в `quick.rs`.
- Окно: `src/lib/batch.svelte.ts` (`Batch`: пауза, отмена, отчёт) берёт план у команды `batch_plan` и гоняет файлы через обычные команды тула; панель — `BatchBar.svelte`. Тул даёт задачу на файл (`work(item)` → `Outcome`) и умеет отменить свои идущие задачи (`cancelJobs`).

## Пакеты (Фаза 6)

Тяжёлое не входит в установщик (решения Q11 и 28): установщик маленький, остальное «качается» при первом использовании.

```
%LOCALAPPDATA%\morytools\packs\
  ffmpeg\            pack.json  bin\ffmpeg.exe  bin\ffprobe.exe  LICENSE.txt
  realesrgan\        pack.json  bin\realesrgan-ncnn-vulkan.exe  models\*.param|*.bin  LICENSE*
  onnxruntime\       pack.json  bin\onnxruntime.dll  bin\DirectML.dll  LICENSE*
  birefnet\          pack.json  models\birefnet.onnx  LICENSE-BiRefNet.txt
  sam2\              pack.json  models\encoder.onnx|decoder.onnx  LICENSE-SAM2.txt
  libreoffice\  calibre\  inkscape\  ghostscript\  mupdf\  uniconvertor\  pandoc\
  ocr-eng\  ocr-rus\ …  pack.json  tessdata\<код>.traineddata   (языки OCR, по пакету на язык)
```

`pack.json`: `{ id, version, files: [{ path, sha256 }], licenses: [...], size }`. Источник — GitHub Releases этого репозитория (пока он приватный, скачивание не работает → «Установить из файла…»). Скачивание учитывает «Разрешить сеть». Хеши проверяются до распаковки.

Почему отдельными процессами, а не библиотеками (D-003): размер, лицензии (GPL/AGPL остаются в своих программах) и изоляция падений.

## GPU и ML

- Upscale: Real-ESRGAN-ncnn-vulkan (Vulkan, любая видеокарта) как внешняя программа (D-004).
- Remove background: ONNX Runtime (`ort`, `load-dynamic`) в процессе, DirectML / CPU (D-005, D-026).
- Видео: NVENC / AMF / QSV через FFmpeg, откат на CPU.
- Выбор устройства — Settings → Performance.

## i18n

- Фронтенд: механизм из Rebuffer (`src/lib/i18n/index.svelte.ts`), `en.json` — контракт, остальные языки повторяют его ключи; отсутствующий ключ → английский. Языки — как в Rebuffer, без арабского: en, zh, fr, de, it, ja, pt, ru, es (D-096).
- Rust не выдаёт пользовательский текст: ошибки — коды. Исключения — меню Проводника, заголовок и итог быстрого действия. Их Rust берёт из тех же JSON: `mory_core::i18n` (`include_str!`, `Texts::get`/`fill`), ключи `shell.*` и `quick.*`. Язык для них — `crate::system_language::texts(&settings.general.language)`. Смена языка в `set_settings` переписывает меню.
- Язык «как в Windows»: WebView2 всегда отвечает `en-US`, поэтому системный язык берётся из Rust (`get_system_languages` → `setSystemLanguages`). Rust выбирает так же (`mory_core::i18n::resolve`). Окно быстрого действия выбирает язык само, установщик берёт язык Windows.
- Добавить язык: `locales/xx.json`; `DICTS` и `LANGUAGE_NAMES` в `index.svelte.ts`; `LOCALES` и `source()` в `crates/mory-core/src/i18n.rs`. Тест `every_locale_parses_and_has_every_english_key` проверяет ключи и `{подстановки}`.
- Название тула (`tool.<id>.name`) должно влезать в табличку карточки на главном экране: до 200 px.
- `t()` в `const` на верхнем уровне компонента не следит за языком. Списки с подписями — через `$derived`.
- Меню на другом языке: `cargo run -p mory-cli -- menu-preview image --all --lang ru`.

## Настройки

`mory-core/src/settings.rs`: все структуры с `#[serde(default)]` (старые и новые версии файла читаются), атомарная запись (tmp + rename), битый файл переименовывается в `.bad` и не мешает запуску. Читается и приложением, и быстрыми действиями, и CLI.

## Тесты

- Логика — unit-тесты в каждом крейте (`cargo test --workspace`).
- Тулы — на сгенерированных картинках в tempdir (см. `crop_stretch.rs`); для Compress — набор файлов `tests/fixtures/` и сравнение по DSSIM.
- Внешние программы — тест раннера на `sh` / `cmd`, отдельные тесты интеграции с пакетами помечены `#[ignore]` и запускаются вручную.
- CI: `windows-latest`, fmt + clippy `-D warnings` + тесты + svelte-check; установщик собирается на `main`.

## Раскладка репозитория

```
.github/workflows/build.yml   CI
crates/                       Rust-крейты (выше)
src-tauri/                    приложение Tauri (иконки пока от Rebuffer)
src/                          фронтенд
  App.svelte  main.ts
  routes/     Home, ToolPage, Planned, Settings
  tools/      UI конкретных тулов (crop-stretch/…)
  lib/        ipc, types, keys, format, stores/, i18n/, styles/ (11 тем), components/
docs/                         эта документация, tools/<tool>.md — спеки
tools/gen_themes.py           генератор тем (из Rebuffer)
ROADMAP.md  README.md  LICENSE
```
