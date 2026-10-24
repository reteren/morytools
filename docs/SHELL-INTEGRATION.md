# Интеграция с Проводником (ПКМ)

> Фаза 4 (этап A — классическое меню), Фаза 12 (этап B — новое меню Windows 11).
> Код: `crates/mory-shell` — меню как данные (`build_menu`) и запись в реестр (`registry`). Логика проверена тестами, запись в реестр ждёт первой сборки на Windows.

Важная фича: правая кнопка по файлу → **morytools ▸** с тулами, которые подходят этому типу файла.

## Как выглядит

```
photo.png ▸ morytools ▸ Compress                         ← быстро, без окна
                        Crop & Stretch ▸ 1/2 · 1/4 · Open in morytools…
                        Crop & Stretch                   ← открывает тул
                        Convert to ▸ PNG · JPG · WEBP · AVIF · ICO · PDF · Other…
                        Upscale ▸ x2 · x4 · Open in morytools…
                        Remove background                ← быстро
                        Texture Ripper
                        Create ICO ▸ Default sizes · Open in morytools…
                        Metadata ▸ Strip all · View…
                        Color Picker
                        Sprite Sheet

video.mp4 ▸ morytools ▸ Compress · Crop & Stretch ▸ Open… · Convert to ▸ MP4 · WEBM · GIF · MP3 · Other… · Metadata ▸ … · Sprite Sheet
song.mp3  ▸ morytools ▸ Compress · Crop & Stretch · Convert to ▸ MP3 · WAV · FLAC · OGG · Other… · Metadata ▸ …
doc.pdf   ▸ morytools ▸ Convert to ▸ DOCX · XLSX · JPG · PNG · Other… · Metadata ▸ … · PDF Editor
```

Посмотреть точное меню без Windows: `morytools-cli menu-preview image --all` (или `video`, `audio`, `pdf`, …).

**В меню попадает тул, только если он одновременно** включён в настройках и умеет обработать **это расширение** сегодня (`mory_tools::opens(tool, ext)`). Меню пишется отдельно для каждого расширения, поэтому никогда не предлагает того, что ничего не делает: сейчас это Compress и Crop & Stretch на png/jpg/gif/webp/bmp/tiff/ico (+tga у Crop), а на mp4, avif, pdf меню нет совсем. Меню растёт вместе с роадмапом.

## Два вида пунктов

- **Быстрое действие** (`--quick`): окно не открывается. Файлы обрабатываются с настройками по умолчанию, сохраняются по правилам Output (папка или рядом с оригиналом, шаблон имени, конфликты; «спросить» в этом режиме превращается в «добавить номер») и появляется уведомление Windows: «30 файлов · −68% · Открыть папку».
- **Открыть в morytools** — открывает тул с этими файлами.

## Этап A: классическое меню через реестр (Фаза 4)

На Windows 11 оно находится в «Показать дополнительные параметры» (Shift+F10), на Windows 10 — сразу в меню.

Всё пишется в **HKCU**, поэтому права администратора не нужны и меню принадлежит текущему пользователю:

```
HKCU\Software\Classes\SystemFileAssociations\.png\shell\morytools
    MUIVerb          = "morytools"
    Icon             = "C:\...\morytools.exe",0
    SubCommands      = ""                  ← делает пункт подменю
    MultiSelectModel = "Player"            ← не прятать меню при >15 выделенных файлах
    shell\
      02_crop-stretch\
        MUIVerb      = "Crop & Stretch"
        SubCommands  = ""
        shell\
          01_half\
            MUIVerb  = "1/2"
            command\(Default) = "C:\...\morytools.exe" --tool crop-stretch --action half --quick -- "%1"
```

- Регистрируется **на каждое расширение** из списков `MediaKind` (`crates/mory-core/src/media.rs`), а не на «perceived type», чтобы точно контролировать, где появляется меню.
- Ключи с префиксом `01_`, `02_` — Проводник сортирует пункты по имени ключа.
- `&` в названии — акселератор, поэтому «Crop && Stretch».
- Проводник перечитывает ключи при каждом ПКМ, перезапускать его не нужно.

**Кто пишет:** установщик NSIS вызывает `morytools.exe --register-shell`, деинсталлятор — `--unregister-shell`. Галочка в настройках делает то же самое из приложения (Фаза 4). Смена языка интерфейса перезаписывает подписи.

### Несколько выделенных файлов

Классическое меню с `%1` запускает **отдельный процесс на каждый файл**. Поэтому:
1. Первый процесс становится главным (single-instance plugin), остальные передают ему свои аргументы и сразу выходят.
2. Главный процесс копит запросы, пока 300 мс не приходит новых, склеивает запросы с одинаковым намерением (`LaunchRequest::same_intent`: тот же тул, действие, режим) и обрабатывает их **одной пачкой** с одним уведомлением (`src-tauri/src/launches.rs`, `quick.rs`). Окно стартует скрытым и показывается, только если запуск — не быстрое действие; процесс, запущенный ради быстрого действия, сам завершается после уведомления.
3. Временная папка (`session-<pid>`) другого процесса удаляется, только если тот процесс уже не жив — иначе каждый запуск из Проводника стирал бы несохранённые результаты открытого окна.

Замер (2026-10-24): 30 процессов `--tool compress --quick` одновременно → одна пачка, 30 файлов, все процессы завершились через ≈ 2,1 с.

Проверить в Фазе 4:
- [ ] лимит выделения (по умолчанию Windows прячет статические пункты при > 15 файлах; `MultiSelectModel=Player` это снимает — проверить на 10 и 11);
- [ ] что при 200 файлах не открывается 200 окон (single instance должен успевать);
- [ ] запасной путь без лимитов — ярлык morytools в папке «Отправить» (`shell:sendto`): все выделенные файлы приходят **одним** вызовом.

## Этап B: новое меню Windows 11 (Фаза 12)

Чтобы пункт был в коротком меню Windows 11 (без «Показать дополнительные параметры»), нужен COM-объект **`IExplorerCommand`** (DLL на Rust через крейт `windows`) и **идентичность пакета** (sparse MSIX package), зарегистрированная вместе с приложением.

- Плюс: получает все выделенные файлы **одним** вызовом (`IShellItemArray`), без лимитов и без 200 процессов.
- Минус: sparse package нужно **подписать**. Без купленного сертификата — самоподписанный, который установщик кладёт в доверенные (требует админа, выглядит подозрительно). Решение примем ближе к Фазе 12; классическое меню остаётся в любом случае.

## Командная строка (контракт)

```
morytools.exe [--tool <id>] [--action <name>] [--quick] [--] [files…]
morytools.exe --register-shell | --unregister-shell
```

`<id>`: `compress`, `crop-stretch` (старый `resize` читается так же), `converter`, `upscale`, `texture-ripper`, `remove-background`, `ico-generator`, `metadata`, `color-picker`, `sprite-sheet`, `pdf-editor`.
`<action>`: `half`, `quarter` (crop-stretch) · `x2`, `x4` (upscale) · `to:<ext>` (converter) · `strip` (metadata).

Парсер: `crates/mory-core/src/launch.rs` (с тестами, включая цикл «команда меню → парсер»).
