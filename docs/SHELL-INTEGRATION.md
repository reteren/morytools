# Интеграция с Проводником (ПКМ)

> Фаза 4 (этап A — классическое меню), Фаза 12 (этап B — новое меню Windows 11).
> Код: `crates/mory-shell` — меню как данные (`build_menu`) и запись в реестр (`registry`). Логика проверена тестами, запись в реестр ждёт первой сборки на Windows.

Важная фича: правая кнопка по файлу → **morytools ▸** с тулами, которые подходят этому типу файла.

## Как выглядит

```
photo.png ▸ morytools ▸ Compress                         ← быстро, без окна
                        Crop & Stretch                   ← сразу открывает программу (2.3.4)
                        Crop & Stretch                   ← открывает тул
                        Convert to ▸ JPG · WEBP · … · QOI │ PDF │ SVG · EPS · … │ Other…   (│ — линия между группами)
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

- **Быстрое действие** (`--quick`): главное окно не открывается. Файлы обрабатываются с настройками по умолчанию и сохраняются **рядом с оригиналом** (2.3.4, D-054: из PNG в папке получается JPG в той же папке), имя и конфликты — по правилам Output («спросить» превращается в «добавить номер»).
  - Пока идёт обработка, справа внизу висит маленькое окно прогресса (`src-tauri/src/quick_window.rs`, `src/quick/QuickProgress.svelte`): балка-заголовок с названием действия, ржавая плита, прорезь, по которой едет пила, проценты, «N of M» и Cancel. Через 2,6 с после конца показывает итог («Done · 3 files · −40%») и закрывается. Фокус у Проводника не отнимает.
  - Галочка в настройках «Show a small progress window for quick actions» (по умолчанию включена, `shell.quickProgress`). Без окна — только уведомление Windows в конце: «30 файлов · −68%».
- **«Convert to ▸»** — все форматы, в которые файл переводится сегодня (движки + установленные пакеты), а не короткий список (2.3.4). С 2.3.5 они идут прямо в подменю, без ступеньки «Images ▸» (автор), а группы (картинки, документы, вектор…) разделены линией. В конце — «Other…» (открыть тул).
- **Открыть в morytools** — открывает тул с этими файлами.

## Этап A: классическое меню через реестр (Фаза 4)

На Windows 11 оно находится в «Показать дополнительные параметры» (Shift+F10), на Windows 10 — сразу в меню.

> **С 2.3.5 (D-055) классическое меню рисует `morytools_shell.dll`** как обработчик `IContextMenu` (`crates/mory-shell-ext/src/context_menu.rs`), так же устроены меню 7-Zip и WinRAR. Причина: каскад из ключей реестра (статический или через `ExplorerCommandHandler`) Windows обрезает до **16 пунктов на всё дерево**, остальное молча пропадает. Автор видел Compress, Crop, Convert, Images и 12 форматов, а Upscale, Remove background и прочие тулы исчезли. Замерено программой `--example classic`: статический каскад и `ExplorerCommandHandler` обрываются на 16-м пункте, `IContextMenu` показывает всё.
>
> Как это записано в реестре (`mory_shell::registry`):
> - само меню хранится как данные: `HKCU\Software\morytools\ExplorerMenu\.<ext>`, в том же формате ключей, что ниже (`MUIVerb`, `command`, `shell\…`). Линия над пунктом задаётся так: `CommandFlags = 0x20`;
> - обработчик: `HKCU\Software\Classes\SystemFileAssociations\.<ext>\shellex\ContextMenuHandlers\morytools` = `{7b3f9e2a-5c41-4d8e-9a6f-2e1c0b8d4f63}`;
> - класс: `Software\Classes\CLSID\{7b3f9e2a-…}\InprocServer32` = DLL из папки установки, `ThreadingModel = Apartment`. Он пишется в HKCU и, если процесс повышен (установщик), ещё и в HKLM. **Повышенный Проводник** (UAC выключен, как у автора) не грузит обработчики, класс которых есть только в HKCU: это замерено, с HKLM всё грузится;
> - клик запускает `morytools.exe` один раз со **всеми** выделенными файлами, без лимита в 15 файлов и без сотни процессов;
> - без DLL (dev-сборка, установщик без release-конфига) пишется старый статический каскад, описанный ниже, и Windows обрезает его до 16 пунктов.
>
> DLL работает внутри `explorer.exe`. Установщик переименовывает загруженную DLL в `.old` перед заменой, как и раньше.

Старая схема, статический каскад (теперь только без DLL). Всё пишется в **HKCU**, поэтому права администратора не нужны и меню принадлежит текущему пользователю:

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

## Этап B: новое меню Windows 11 (Фаза 12, 2.3.2, D-052)

Пункт morytools в коротком меню Windows 11, без «Показать дополнительные параметры».

**Как устроено.**
- `crates/mory-shell-ext` → `morytools_shell.dll`: COM-объект `IExplorerCommand` (CLSID `d4fdf1b9-2e2e-4c4a-96c1-1aa2f7cd2147`). Своего меню у него нет: он читает дерево меню из `HKCU\Software\morytools\ExplorerMenu\.<ext>` (подписи, порядок, команды, линии между группами; с 2.3.5, раньше — классическое меню этапа A) и показывает те же пункты. Поэтому настройки (какие тулы включены, какие пакеты стоят) действуют на оба меню сразу. Тип файла берётся по первому выделенному файлу.
- Клик запускает `morytools.exe` с аргументами пункта и **всеми** выделенными файлами одним процессом (`IShellItemArray`), без лимита в 15 файлов и без сотни процессов.
- Windows пускает в короткое меню только программы с «удостоверением пакета». Его даёт пакет с внешним расположением (`src-tauri/shell-package/AppxManifest.xml`): в самом пакете только манифест и значки, а `morytools.exe` и DLL лежат в папке установки (external location). DLL работает в `dllhost` (`com:SurrogateServer`): если она упадёт, Проводник не упадёт.
- Пакет **не подписан**: в `Publisher` стоит особый OID (`OID.2.25.311729368913984317654407730594956997722=1`), ставится `Add-AppxPackage -AllowUnsigned`. Это есть только в Windows 11 (сборка 22000+). Неподписанный пакет с исполняемым кодом ставится для всех пользователей, поэтому нужны права администратора.

**Кто ставит.** Галочка «Also in the short Windows 11 menu» в настройках (видна на Windows 11 при включённом меню Проводника). Она запускает `morytools.exe --register-win11-menu`. Без прав администратора эта команда сама перезапускается с ними (окно UAC) и выполняет `Add-AppxPackage … -ExternalLocation <папка установки> -AllowUnsigned`. Выключение — `--unregister-win11-menu` (`Remove-AppxPackage -AllUsers`). Отказ в UAC — код 1223, в настройках сообщение «ничего не изменилось».

**Без дубля.** Пакетный пункт Windows показывает и в «Показать дополнительные параметры». Пока пакет зарегистрирован, обработчик классического меню не регистрируется (с 2.3.5; раньше классическая запись получала `LegacyDisable`). Пункт пакета в классическом меню — это `IExplorerCommand`, и там Windows тоже может обрезать дерево до 16 пунктов (не проверено). Зарегистрирован ли пакет, видно по ключу `…\AppModel\Repository\Packages\reteren.morytools.ExplorerMenu_*` в HKCU (`mory_shell::registry::win11_package_registered`).

**Установщик** (`installer/shell-menu.nsh`):
- перед установкой переименовывает старую DLL в `.old` (её может держать `dllhost`; загруженную DLL нельзя перезаписать, но можно переименовать);
- при настоящем удалении снимает пакет. Деинсталлятор, запущенный установщиком при обновлении, работает прямо из папки программы (`$EXEDIR = $INSTDIR`) и пакет не трогает: после обновления DLL на том же месте, меню продолжает работать.

**Сборка.** `npx tauri build --config src-tauri/tauri.release.conf.json`: `tools/build-shell-package.mjs` собирает DLL (release) и `morytools-shell.msix` (`makeappx pack /nv`, версия = версия приложения + `.0`) в `src-tauri/shell-package/out/`, конфиг кладёт оба файла рядом с exe. Обычный `tauri build` / `tauri dev` их не требует.

**Проверка без Проводника.**
- `cargo run -p mory-shell-ext --example probe -- <файлы…>`: создаёт объект через регистрацию пакета, как Проводник, и печатает дерево меню. С `PROBE_INVOKE=<подпись>` ещё и нажимает пункт.
- `--example classic -- <файл>[|<файл>…] [Подпись]`: строит классическое меню файла так же, как Проводник, и печатает его. С подписью пункта печатает и его подменю. С `CLASSIC_INVOKE=<подпись>` нажимает пункт. Важно: из повышенного процесса обработчики с классом только в HKCU не грузятся.

## Типы файлов: PSD, PSB, .mtproj (D-097)

Та же регистрация делает .psd, .psb и .mtproj файлами morytools: иконка автора (`icons\psd.ico` рядом с exe) и открытие в Editor двойным кликом. Расширение забирается у прежнего владельца (у автора — Photoshop), тот запоминается в `HKCU\Software\Classes\.<ext>` → `morytools.previous` и остаётся в «Открыть с помощью». Выключение меню в Settings и удаление программы возвращают расширение ему. При каждом запуске morytools забирает расширения назад, если их взяла другая программа (обновление Photoshop).

```
HKCU\Software\Classes\morytools.psd        = "Photoshop document"
    DefaultIcon                            = C:\...\icons\psd.ico,0
    shell\open\command                     = "C:\...\morytools.exe" --tool editor -- "%1"
HKCU\Software\Classes\morytools.project    = "morytools project"   (так же)
HKCU\Software\Classes\.psd                 = morytools.psd
    morytools.previous                     = Photoshop.Image.26
    OpenWithProgids\                         morytools.psd, Photoshop.Image.26
```

## Командная строка (контракт)

```
morytools.exe [--tool <id>] [--action <name>] [--quick] [--] [files…]
morytools.exe --register-shell | --unregister-shell
```

`<id>`: `compress`, `crop-stretch` (старый `resize` читается так же), `converter`, `upscale`, `texture-ripper`, `remove-background`, `ico-generator`, `metadata`, `color-picker`, `sprite-sheet`, `pdf-editor`.
`<action>`: `half`, `quarter` (crop-stretch) · `x2`, `x4` (upscale) · `to:<ext>` (converter) · `strip` (metadata).

Парсер: `crates/mory-core/src/launch.rs` (с тестами, включая цикл «команда меню → парсер»).
