<!--
  Color Picker (docs/tools/color-picker.md): an eyedropper with a loupe and
  the main colours of a picture.

    files (left) · zoomable picture with a loupe at the cursor (center) · colour, contrast, history, palette (right)

  Pixels are read here from the picture itself (canvas, CORS-enabled asset
  URL), so hovering and picking cost no IPC. "Pick from screen" snapshots
  every monitor (this window left out of the shot) and opens the shot like any
  picture. The palette and its export run in Rust.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'

  import Dropdown from '../../lib/components/Dropdown.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import SawSpinner from '../../lib/components/SawSpinner.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, shortcutKey } from '../../lib/keys'
  import { onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FileInfo, PaletteColor, SimilarColors } from '../../lib/types'
  import { contrast, format, FORMATS, hex, oklch, parseHex, sortHue, type Rgb } from '../../lib/color'

  interface Item {
    info: FileInfo
    palette: PaletteColor[] | null
    paletteError: string | null
  }

  const LOUPE = 132 // px on screen
  const ZOOM = 12 // screen px per picture pixel in the loupe
  const HISTORY_KEY = 'morytools.colorPicker.history'
  const HISTORY_MAX = 20
  const SIMILAR_KEY = 'morytools.colorPicker.similar'
  const SIMILAR_COUNTS = [3, 5, 8] as const
  const EXPORTS = ['png', 'gpl', 'ase', 'hex', 'css', 'json'] as const
  type ExportFormat = (typeof EXPORTS)[number]
  type SortBy = 'share' | 'hue' | 'lightness'

  let items = $state<Item[]>([])
  let selected = $state(0)
  let canvas = $state<ImageCanvas>()
  let scale = $state(1)
  let stage = $state<HTMLElement>()
  let loupeCanvas = $state<HTMLCanvasElement>()
  let loupe = $state<{ x: number; y: number; px: number; py: number } | null>(null)
  let hover = $state<Rgb | null>(null)
  let color = $state<Rgb | null>(null)
  let compareWith = $state<Rgb | null>(null)
  let history = $state<string[]>(loadHistory())
  let count = $state(8)
  let sortBy = $state<SortBy>('share')
  let exportFormat = $state<ExportFormat>('gpl')
  let paletteBusy = $state(false)
  let capturing = $state(false)
  let similarCount = $state<number>(loadSimilarCount())
  let showSimilar = $state(true)
  /** Shades near the picked colour on the current picture. */
  let similar = $state<{ path: string; key: string; result: SimilarColors } | null>(null)
  let dimCanvas = $state<HTMLCanvasElement>()
  let similarTimer: ReturnType<typeof setTimeout> | null = null
  let similarJob: string | null = null
  let paletteTimer: ReturnType<typeof setTimeout> | null = null
  let paletteJob: string | null = null
  let source: HTMLImageElement | null = null
  const reader = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!

  const current = $derived(items[selected])
  const sorted = $derived.by(() => {
    const list = [...(current?.palette ?? [])]
    const rgb = (c: PaletteColor): Rgb => ({ r: c.rgb[0], g: c.rgb[1], b: c.rgb[2] })
    if (sortBy === 'hue') list.sort((a, b) => sortHue(rgb(a)) - sortHue(rgb(b)))
    else if (sortBy === 'lightness') list.sort((a, b) => oklch(rgb(b)).l - oklch(rgb(a)).l)
    return list
  })
  const ratio = $derived(color && compareWith ? contrast(color, compareWith) : null)

  // ---- intake -----------------------------------------------------------------

  function add(files: FileInfo[]): void {
    const before = items.length
    for (const info of files) {
      if ((info.kind !== 'image' && info.kind !== 'animated') || info.width === null) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({ info, palette: null, paletteError: null })
    }
    // A new picture (a screen shot, a paste) is what the user wants to pick from.
    if (items.length > before) select(before)
  }

  onMount(() => {
    add(takePending())
    const off = onFiles(add)
    return () => {
      off()
      if (paletteTimer) clearTimeout(paletteTimer)
      if (paletteJob) void ipc.cancelJob(paletteJob)
      if (similarTimer) clearTimeout(similarTimer)
      if (similarJob) void ipc.cancelJob(similarJob)
    }
  })

  function select(i: number): void {
    selected = i
    loupe = null
    hover = null
    if (items[i] && !items[i]!.palette) schedulePalette()
  }

  function removeItem(i: number): void {
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }

  // The loupe and the picker read from a CORS-enabled copy of the picture.
  $effect(() => {
    const path = current?.info.path
    source = null
    if (!path) return
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.src = ipc.fileUrl(path)
    img.decode().then(() => {
      if (current?.info.path === path) source = img
    }, () => {})
  })

  // ---- reading pixels ---------------------------------------------------------------

  /** The colour of the pixel at (x, y); null where it is fully transparent. */
  function sample(x: number, y: number): Rgb | null {
    if (!source) return null
    reader.canvas.width = 1
    reader.canvas.height = 1
    reader.clearRect(0, 0, 1, 1)
    reader.drawImage(source, x, y, 1, 1, 0, 0, 1, 1)
    const [r, g, b, a] = reader.getImageData(0, 0, 1, 1).data
    if (!a) return null
    return { r: r!, g: g!, b: b! }
  }

  function pointAt(e: PointerEvent | MouseEvent): { x: number; y: number } | null {
    if (!canvas || !current) return null
    const p = canvas.clientToImage(e.clientX, e.clientY)
    const x = Math.floor(p.x)
    const y = Math.floor(p.y)
    if (x < 0 || y < 0 || x >= (current.info.width ?? 0) || y >= (current.info.height ?? 0)) return null
    return { x, y }
  }

  function move(e: PointerEvent): void {
    const p = pointAt(e)
    if (!p || !stage) {
      loupe = null
      hover = null
      return
    }
    const rect = stage.getBoundingClientRect()
    let x = e.clientX - rect.left + 24
    let y = e.clientY - rect.top + 24
    if (x + LOUPE > rect.width) x -= LOUPE + 48
    if (y + LOUPE + 28 > rect.height) y -= LOUPE + 76
    loupe = { x, y, px: p.x, py: p.y }
    hover = sample(p.x, p.y)
  }

  function pick(e: MouseEvent): void {
    if (e.button !== 0) return
    const p = pointAt(e)
    if (!p) return
    const c = sample(p.x, p.y)
    if (c) setColor(c)
  }

  function setColor(c: Rgb): void {
    if (color && hex(color) !== hex(c)) compareWith = color
    color = c
    remember(hex(c))
  }

  // Pixels around the cursor with a pixel grid; the centre pixel framed.
  $effect(() => {
    const l = loupe
    const ctx = loupeCanvas?.getContext('2d')
    if (!l || !ctx || !source) return
    const span = Math.ceil(LOUPE / ZOOM)
    const half = Math.floor(span / 2)
    ctx.imageSmoothingEnabled = false
    ctx.clearRect(0, 0, LOUPE, LOUPE)
    ctx.drawImage(source, l.px - half, l.py - half, span, span, 0, 0, span * ZOOM, span * ZOOM)
    const style = getComputedStyle(loupeCanvas!)
    ctx.strokeStyle = style.getPropertyValue('--overlay-1') || 'rgba(255,255,255,0.15)'
    ctx.lineWidth = 1
    ctx.beginPath()
    for (let i = 0; i <= span; i++) {
      ctx.moveTo(i * ZOOM + 0.5, 0)
      ctx.lineTo(i * ZOOM + 0.5, LOUPE)
      ctx.moveTo(0, i * ZOOM + 0.5)
      ctx.lineTo(LOUPE, i * ZOOM + 0.5)
    }
    ctx.stroke()
    // The pixel that is picked, in the accent colour.
    const at = half * ZOOM
    ctx.strokeStyle = style.getPropertyValue('--accent') || '#7aa2ff'
    ctx.lineWidth = 2
    ctx.strokeRect(at + 1, at + 1, ZOOM - 1, ZOOM - 1)
  })

  // ---- copying and history ---------------------------------------------------------

  async function copyText(text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text)
      toast(t('color.copied', { value: text }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function loadHistory(): string[] {
    try {
      const list = JSON.parse(localStorage.getItem(HISTORY_KEY) ?? '[]')
      return Array.isArray(list) ? list.filter((h) => typeof h === 'string' && parseHex(h)).slice(0, HISTORY_MAX) : []
    } catch {
      return []
    }
  }

  function remember(h: string): void {
    history = [h, ...history.filter((x) => x !== h)].slice(0, HISTORY_MAX)
    try {
      localStorage.setItem(HISTORY_KEY, JSON.stringify(history))
    } catch {
      // History is a convenience; a full or blocked storage loses nothing else.
    }
  }

  function clearHistory(): void {
    history = []
    try {
      localStorage.removeItem(HISTORY_KEY)
    } catch {}
  }

  function swap(): void {
    if (!color || !compareWith) return
    ;[color, compareWith] = [compareWith, color]
  }

  // ---- screen -----------------------------------------------------------------------

  async function pickFromScreen(): Promise<void> {
    if (capturing) return
    capturing = true
    try {
      const path = await ipc.captureScreen()
      // Staged files carry a counter prefix; the list shows the plain name.
      add((await ipc.probeFiles([path])).map((info) => ({ ...info, name: info.name.replace(/^\d+-/, '') })))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      capturing = false
    }
  }

  // ---- similar colours --------------------------------------------------------------

  function loadSimilarCount(): number {
    const n = Number(localStorage.getItem(SIMILAR_KEY))
    return (SIMILAR_COUNTS as readonly number[]).includes(n) ? n : 5
  }

  function setSimilarCount(n: number): void {
    similarCount = n
    try {
      localStorage.setItem(SIMILAR_KEY, String(n))
    } catch {}
  }

  // Picking a colour (or another picture, or another count) looks for its
  // shades on the picture; only the latest request's answer is kept.
  $effect(() => {
    const path = current?.info.path
    const c = color
    const n = similarCount
    if (similarTimer) clearTimeout(similarTimer)
    if (!path || !c) {
      similar = null
      return
    }
    const key = `${path}|${hex(c)}|${n}`
    if (similar?.key === key) return
    similarTimer = setTimeout(() => void findSimilar(path, c, n, key), 120)
  })

  async function findSimilar(path: string, c: Rgb, n: number, key: string): Promise<void> {
    if (similarJob) void ipc.cancelJob(similarJob)
    const jobId = ipc.newJobId('color-picker')
    similarJob = jobId
    try {
      const result = await ipc.colorSimilar(jobId, path, [c.r, c.g, c.b], n)
      if (similarJob === jobId) similar = { path, key, result }
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled' && similarJob === jobId) toast(errorText(err))
    } finally {
      if (similarJob === jobId) similarJob = null
    }
  }

  // The dimming over everything that is not similar: the scrim colour kept
  // where the mask is opaque. (CSS and SVG masks do not take the asset
  // protocol's pictures in WebView2; a canvas does.)
  $effect(() => {
    const cv = dimCanvas
    const mask = similar?.result.mask
    if (!cv || !mask) return
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.src = ipc.fileUrl(mask)
    img.decode().then(() => {
      if (similar?.result.mask !== mask) return
      cv.width = img.naturalWidth
      cv.height = img.naturalHeight
      const ctx = cv.getContext('2d')!
      ctx.globalCompositeOperation = 'source-over'
      ctx.fillStyle = getComputedStyle(cv).getPropertyValue('--scrim-1')
      ctx.fillRect(0, 0, cv.width, cv.height)
      ctx.globalCompositeOperation = 'destination-in'
      ctx.drawImage(img, 0, 0)
    }, () => {})
  })

  // ---- palette ----------------------------------------------------------------------

  function paletteChanged(): void {
    for (const item of items) {
      item.palette = null
      item.paletteError = null
    }
    schedulePalette()
  }

  function schedulePalette(): void {
    if (paletteTimer) clearTimeout(paletteTimer)
    paletteTimer = setTimeout(() => {
      paletteTimer = null
      void extract()
    }, 300)
  }

  async function extract(): Promise<void> {
    const item = current
    if (!item || item.palette) return
    if (paletteJob) {
      // The running one finishes first, then the selection is looked at again.
      schedulePalette()
      return
    }
    const jobId = ipc.newJobId('color-picker')
    paletteJob = jobId
    paletteBusy = true
    try {
      item.palette = await ipc.colorPalette(jobId, item.info.path, { count, method: 'kmeans', ignoreExtremes: false })
      item.paletteError = null
    } catch (e) {
      item.paletteError = errorText(ipc.asMoryError(e))
    } finally {
      paletteJob = null
      paletteBusy = false
    }
    if (current && !current.palette && !current.paletteError) schedulePalette()
  }

  async function exportPalette(): Promise<void> {
    const item = current
    if (!item?.palette?.length) return
    const name = item.info.name.replace(/\.[^.]+$/, '')
    try {
      const staged = await ipc.paletteExport(sorted, name, exportFormat)
      const dest = await save({
        defaultPath: `${name}_palette.${exportFormat}`,
        filters: [{ name: exportFormat.toUpperCase(), extensions: [exportFormat] }],
      })
      if (!dest) return
      const path = await ipc.saveResultTo(staged.path, dest)
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  // ---- keys -------------------------------------------------------------------------

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen()) return
    if (e.defaultPrevented || isEditable(e.target)) return
    if (actionFor(e) === 'copy' && color) {
      void copyText(hex(color))
      e.preventDefault()
      return
    }
    if (!e.ctrlKey && !e.altKey && !e.metaKey && shortcutKey(e) === 's') {
      void pickFromScreen()
      e.preventDefault()
    }
  }
</script>

<svelte:window onkeydowncapture={onKey} />

<div class="tool">
  <!-- files -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => select(i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" />
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small muted">{item.info.width} × {item.info.height}</span>
          </span>
        </button>
        <button class="btn ghost x" title={t('files.remove')} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- picture -->
  <main class="stage well" bind:this={stage}>
    {#if !current}
      <div class="empty">
        <EmptyIntake />
        <button class="btn" disabled={capturing} onclick={pickFromScreen} title="S">{t('color.fromScreen')}</button>
      </div>
    {:else}
      {#key current.info.path}
        <ImageCanvas bind:this={canvas} bind:scale path={current.info.path} width={current.info.width ?? 1} height={current.info.height ?? 1}>
          <svg
            class="overlay"
            viewBox="0 0 {current.info.width} {current.info.height}"
            role="presentation"
            onpointermove={move}
            onpointerleave={() => { loupe = null; hover = null }}
            onclick={pick}
          ></svg>
          {#if showSimilar && similar && similar.path === current.info.path}
            <!-- Everything but the similar pixels is dimmed: the mask is opaque there. -->
            <canvas class="dim" bind:this={dimCanvas}></canvas>
          {/if}
        </ImageCanvas>
      {/key}
      {#if loupe}
        <div class="loupe" style:left="{loupe.x}px" style:top="{loupe.y}px">
          <canvas bind:this={loupeCanvas} width={LOUPE} height={LOUPE}></canvas>
          {#if hover}
            <span class="loupe-value"><span class="chip" style:background={hex(hover)}></span>{hex(hover)}</span>
          {/if}
        </div>
      {/if}
    {/if}
  </main>

  <!-- colour, contrast, history, palette -->
  <aside class="panel plate rusted beam-l">
    <button class="btn" disabled={capturing} onclick={pickFromScreen} title={`${t('color.fromScreenTip')} (S)`}>{t('color.fromScreen')}</button>

    {#if color}
      <section class="picked">
        <div class="swatch big" style:background={hex(color)}></div>
        <div class="values">
          {#each FORMATS as f (f)}
            <button class="value" title={t('color.copyTip')} onclick={() => copyText(format(color!, f))}>
              <span class="fmt">{t(`color.format.${f}`)}</span>
              <span class="mono">{format(color, f)}</span>
            </button>
          {/each}
        </div>
      </section>
    {:else}
      <p class="small muted">{current ? t('color.clickToPick') : t('color.openPicture')}</p>
    {/if}

    {#if color && current}
      <section class="similar">
        <div class="row-head">
          <span class="label">{t('color.similar')}</span>
          <div class="segments" role="group" aria-label={t('color.similar')}>
            {#each SIMILAR_COUNTS as n (n)}
              <button class="btn" aria-pressed={similarCount === n} onclick={() => setSimilarCount(n)}>{n}</button>
            {/each}
          </div>
        </div>
        {#if similar && similar.path === current.info.path}
          {#if similar.result.colors.length === 0}
            <p class="small muted">{t('color.similarNone')}</p>
          {:else}
            <div class="shades" style:grid-template-columns="repeat({similarCount > 5 ? 4 : similarCount}, 1fr)">
              {#each similar.result.colors as c (c.rgb.join())}
                {@const code = hex({ r: c.rgb[0], g: c.rgb[1], b: c.rgb[2] })}
                <button class="shade" title={t('color.copyTip')} onclick={() => copyText(code)}>
                  <span class="chip-big" style:background={code}></span>
                  <span class="mono">{code}</span>
                </button>
              {/each}
            </div>
          {/if}
          <label class="check">
            <input type="checkbox" bind:checked={showSimilar} />
            <span>{t('color.similarShow', { n: (similar.result.coverage * 100).toFixed(1) })}</span>
          </label>
        {/if}
      </section>
    {/if}

    {#if color && compareWith && ratio !== null}
      <section class="contrast">
        <span class="label">{t('color.contrast')}</span>
        <div class="pair">
          <span class="swatch" style:background={hex(color)}></span>
          <span class="swatch" style:background={hex(compareWith)}></span>
          <span class="ratio mono">{ratio.toFixed(2)} : 1</span>
          <button class="btn ghost" title={t('color.swap')} onclick={swap}>⇄</button>
        </div>
        <div class="sample" style:background={hex(compareWith)} style:color={hex(color)}>{t('color.sampleText')}</div>
      </section>
    {/if}

    {#if history.length > 0}
      <section>
        <div class="row-head">
          <span class="label">{t('color.history')}</span>
          <button class="btn ghost" onclick={clearHistory}>{t('color.clear')}</button>
        </div>
        <div class="swatches">
          {#each history as h (h)}
            <button class="swatch" style:background={h} title={h} aria-label={h} onclick={() => setColor(parseHex(h)!)}></button>
          {/each}
        </div>
      </section>
    {/if}

    {#if current}
      <section class="palette">
        <span class="label">{t('color.palette')}</span>
        <label>
          <span class="row-head small">{t('color.count')} <span class="mono">{count}</span></span>
          <input type="range" min="2" max="32" step="1" value={count} oninput={(e) => { count = e.currentTarget.valueAsNumber; paletteChanged() }} />
        </label>
        {#if paletteBusy && !current.palette}
          <p class="small muted working"><SawSpinner size={16} spill={12} />{t('color.extracting')}</p>
        {:else if current.paletteError}
          <p class="small error-text">{current.paletteError}</p>
        {/if}
        {#if current.palette}
          <Dropdown
            label={t('color.sort')}
            value={sortBy}
            options={[
              { value: 'share', label: t('color.sort.share') },
              { value: 'hue', label: t('color.sort.hue') },
              { value: 'lightness', label: t('color.sort.lightness') },
            ]}
            onChange={(v) => (sortBy = v)}
          />
          <div class="bar">
            {#each sorted as c (c.rgb.join())}
              <span style:background={hex({ r: c.rgb[0], g: c.rgb[1], b: c.rgb[2] })} style:flex-grow={c.share}></span>
            {/each}
          </div>
          <div class="palette-list">
            {#each sorted as c (c.rgb.join())}
              {@const rgb = { r: c.rgb[0], g: c.rgb[1], b: c.rgb[2] }}
              <button class="pal" onclick={() => setColor(rgb)}>
                <span class="swatch" style:background={hex(rgb)}></span>
                <span class="mono">{hex(rgb)}</span>
                <span class="muted small">{(c.share * 100).toFixed(1)}%</span>
              </button>
            {/each}
          </div>
          <div class="export">
            <Dropdown
              label={t('color.exportFormat')}
              value={exportFormat}
              options={EXPORTS.map((f) => ({ value: f, label: t(`color.export.${f}`) }))}
              onChange={(v) => (exportFormat = v)}
            />
            <button class="btn" onclick={exportPalette}>{t('color.export')}</button>
          </div>
        {/if}
      </section>
    {/if}
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 220px 1fr 320px;
    height: 100%;
    min-height: 0;
  }

  .files {
    overflow: auto;
    padding: 6px;
  }

  .file {
    display: flex;
    align-items: center;
    margin-bottom: 6px;
  }

  .file.active {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
    color: var(--text-bright);
  }

  .pick {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    padding: 6px;
    border: 0;
    background: none;
    text-align: start;
    cursor: pointer;
  }

  .pick img {
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    background: var(--well-0);
  }

  .meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-sm);
  }

  .x {
    height: 26px;
    padding: 0 8px;
  }

  .stage {
    position: relative;
    min-width: 0;
    min-height: 0;
  }

  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 16px;
  }

  .overlay {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    cursor: crosshair;
  }

  .dim {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  .loupe {
    position: absolute;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--well-0);
    box-shadow: var(--sunken), 0 0 0 1px var(--hazard);
    pointer-events: none;
  }

  .loupe-value {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
  }

  .chip {
    width: 12px;
    height: 12px;
    border-radius: var(--r-xs);
    border: 1px solid var(--border-2);
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 14px;
    overflow: auto;
    /* clear of the rust that creeps in from the plate's edge */
    padding: 24px 20px 20px;
  }

  .panel > :global(*) {
    flex-shrink: 0;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 12px;
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .palette label {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .picked {
    flex-direction: row;
    align-items: flex-start;
  }

  .swatch {
    flex: none;
    width: 24px;
    height: 24px;
    padding: 0;
    box-shadow: 0 0 0 1px var(--steel-0);
  }

  .swatch.big {
    width: 64px;
    height: 64px;
  }

  .values {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }

  .value {
    display: flex;
    gap: 8px;
    padding: 2px 4px;
    border: 0;
    border-radius: var(--r-xs);
    background: none;
    color: inherit;
    text-align: start;
    cursor: copy;
  }

  .value:hover {
    background: var(--hover);
  }

  .fmt {
    width: 44px;
    color: var(--text-2);
    font-size: var(--fs-xs);
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
  }

  .pair {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .ratio {
    margin-inline-start: 6px;
    font-size: var(--fs-md);
  }

  .sample {
    padding: 8px 10px;
    border-radius: var(--r-sm);
    font-size: var(--fs-md);
  }

  .row-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .swatches {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .swatches .swatch {
    cursor: pointer;
  }

  .bar {
    display: flex;
    height: 20px;
    border-radius: var(--r-sm);
    overflow: hidden;
  }

  .bar span {
    flex-basis: 0;
  }

  .palette-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .pal {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 4px;
    border: 0;
    border-radius: var(--r-xs);
    background: none;
    color: inherit;
    cursor: pointer;
  }

  .pal:hover {
    background: var(--hover);
  }

  .pal .muted {
    margin-inline-start: auto;
  }

  .segments {
    display: flex;
    gap: 4px;
  }

  .segments .btn {
    min-width: 34px;
    padding: 2px 8px;
  }

  .shades {
    display: grid;
    gap: 6px;
  }

  .shade {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: 2px;
    border: 0;
    border-radius: var(--r-sm);
    background: none;
    color: var(--text-2);
    cursor: copy;
  }

  .shade:hover {
    background: var(--hover);
  }

  .chip-big {
    height: 28px;
    box-shadow: 0 0 0 1px var(--steel-0);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-sm);
  }

  .export {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  /* A long format name takes a line of its own. */
  .export > :global(*) {
    flex: 1 1 auto;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  .working {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
</style>
