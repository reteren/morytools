# WebKit check

Run from the repository root with the project's existing Node dependencies, an installed Playwright with matching WebKit and Chromium binaries, and Python with Pillow for comparisons. Playwright 1.56.1 with WebKit build 2215 and Chromium build 1194 was used on Windows.

```powershell
$env:MORY_PLAYWRIGHT = 'C:\path\to\node_modules\playwright'
node tools/webkit-check/run.mjs
node tools/webkit-check/run.mjs scrollbars
python tools/webkit-check/compare.py
```

Omit `MORY_PLAYWRIGHT` if Node already resolves `playwright`. The runner accepts `ui` and `editor` to run either group. `MORY_CHECK_SCREENS=home,editor` limits UI captures. `scrollbars` repeats selected Chromium pages with the headless `--hide-scrollbars` switch removed.

Vite serves the real app on loopback. Each UI capture uses a fresh browser context, a mocked Tauri bridge and a synthetic fixture made in the browser. Requests outside the local server and in-memory assets are blocked. Pack state and backend outputs are fixture data. The Editor probes import the app's actual pixel functions through Vite.

Screenshots, browser logs, control rectangles and raw Editor RGBA data go to `target/webkit-check/`. Comparisons in `compare/` show Chromium on the left. Layout deltas use CSS pixels. Pixel differences use the absolute per-channel difference in bytes, with separate premultiplied values to show the effect of transparency.
