<!--
  ICO Generator (docs/tools/ico-generator.md): multi-size icons, cursors and
  the favicon set out of one picture or SVG.

    file list (left) · every size at its real size on light and dark (center) · sizes and output (right)

  The icon is redrawn shortly after every change: drawing ten small sizes
  takes a fraction of a second. A PNG dropped onto one size becomes that
  size's own picture. An .ico / .cur dropped in shows the images inside it,
  each of which saves as a PNG.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, open, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import Dropdown from '../../lib/components/Dropdown.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { FileInfo, IcoEntry, IcoOutput, IcoParams, IcoResult, MoryError, ResampleFilter } from '../../lib/types'

  interface Item {
    info: FileInfo
    /** An .ico / .cur: shows the images inside instead of building one. */
    icon: boolean
    /** Size → a picture drawn for it. */
    own: Record<number, string>
    hotspot: { x: number; y: number } | null
    result: IcoResult | null
    /** The result no longer matches the settings; a redraw is on its way. */
    dirty: boolean
    entries: IcoEntry[] | null
    entry: number
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  // Mirrors `ico_generator::{SIZES, WINDOWS_SIZES, FAVICON_SIZES}`.
  const SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
  const PRESETS: Record<'windows' | 'favicon' | 'all', number[]> = {
    windows: [16, 20, 24, 32, 40, 48, 256],
    favicon: [16, 32, 48],
    all: SIZES,
  }
  const FAVICON_SIZES = [16, 32, 48, 180, 192, 512]
  const SOURCE_EXTS = ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif', 'tif', 'tiff', 'tga', 'svg']
  const REDRAW_DELAY = 250

  let items = $state<Item[]>([])
  let selected = $state(0)
  let output = $state<IcoOutput>('ico')
  let checked = $state<number[]>([...PRESETS.windows])
  let filters = $state<Record<number, ResampleFilter>>({})
  let allPng = $state(false)
  let redrawTimer: ReturnType<typeof setTimeout> | null = null
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()
  const dpr = window.devicePixelRatio || 1

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const busy = $derived(activeJob !== undefined)
  const rows = $derived(output === 'favicon' ? FAVICON_SIZES : SIZES)
  const entry = $derived(current?.entries?.[current.entry] ?? null)
  const largest = $derived(current?.result?.previews.at(-1) ?? null)

  // ---- intake -----------------------------------------------------------------

  function isIcon(info: FileInfo): boolean {
    return info.ext === 'ico' || info.ext === 'cur'
  }

  function opens(info: FileInfo): boolean {
    return isIcon(info) || info.ext === 'svg' || (info.kind === 'image' && info.width !== null) || info.kind === 'animated'
  }

  function add(files: FileInfo[], at?: { x: number; y: number }): void {
    // One picture dropped onto a size: that size's own picture.
    const target = at && document.elementFromPoint(at.x, at.y)?.closest<HTMLElement>('[data-ico-size]')
    const item = current
    if (target && item && !item.icon && files.length === 1 && SOURCE_EXTS.includes(files[0]!.ext)) {
      setOwn(item, Number(target.dataset.icoSize), files[0]!.path)
      return
    }
    const first = items.length === 0
    for (const info of files) {
      if (!opens(info)) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      const icon = isIcon(info)
      const item: Item = {
        info, icon, own: {}, hotspot: null, result: null, dirty: false, entries: null, entry: 0,
        savedPath: null, error: null, busy: false, cancelling: false, jobId: null, progress: 0,
      }
      items.push(item)
      if (icon) void readEntries(items[items.length - 1]!)
    }
    // Pixel art keeps hard edges at every size.
    if (first && items[0]?.info.pixelArtHint) for (const s of SIZES) filters[s] = 'nearest'
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
    scheduleRedraw()
  }

  async function readEntries(item: Item): Promise<void> {
    try {
      item.entries = await ipc.icoEntries(item.info.path)
      // The largest image first in view.
      item.entry = item.entries.reduce((best, e, i, all) => (e.width > all[best]!.width ? i : best), 0)
    } catch (e) {
      item.error = ipc.asMoryError(e)
    }
  }

  onMount(() => {
    add(takePending())
    const offFiles = onFiles(add)
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      if (redrawTimer) clearTimeout(redrawTimer)
      cancelJobs()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- settings -----------------------------------------------------------------

  /** Any change makes every result stale; the selected one is redrawn and
      keeps showing the old sizes until then. */
  function changed(): void {
    for (const item of items) {
      if (item.icon) continue
      item.savedPath = null
      item.error = null
      if (item === current || item.busy) item.dirty = true
      else item.result = null
    }
    scheduleRedraw()
  }

  function setOutput(value: IcoOutput): void {
    output = value
    changed()
  }

  function toggleSize(size: number, on: boolean): void {
    checked = on ? [...checked.filter((s) => s !== size), size].sort((a, b) => a - b) : checked.filter((s) => s !== size)
    changed()
  }

  function preset(name: keyof typeof PRESETS): void {
    checked = [...PRESETS[name]]
    changed()
  }

  function setFilter(size: number, filter: ResampleFilter): void {
    filters[size] = filter
    changed()
  }

  function setOwn(item: Item, size: number, path: string | null): void {
    if (path === null) delete item.own[size]
    else item.own[size] = path
    item.dirty = true
    item.savedPath = null
    scheduleRedraw()
  }

  async function pickOwn(size: number): Promise<void> {
    const item = current
    if (!item || item.icon) return
    const path = await open({ filters: [{ name: t('ico.ownFilter'), extensions: SOURCE_EXTS }] })
    if (typeof path === 'string') setOwn(item, size, path)
  }

  function setHotspot(e: MouseEvent): void {
    const item = current
    if (!item || output !== 'cur') return
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect()
    const clamp = (v: number) => Math.min(1, Math.max(0, v))
    item.hotspot = { x: clamp((e.clientX - box.left) / box.width), y: clamp((e.clientY - box.top) / box.height) }
    item.dirty = true
    item.savedPath = null
    scheduleRedraw()
  }

  function fileName(path: string): string {
    return path.split(/[\\/]/).pop() ?? path
  }

  // ---- drawing ------------------------------------------------------------------

  function params(item: Item): IcoParams {
    const sizes = output === 'favicon' ? FAVICON_SIZES : checked
    return {
      output,
      sizes: sizes.map((size) => ({ size, filter: filters[size] ?? 'lanczos', source: item.own[size] ?? null })),
      storage: allPng ? 'png' : 'auto',
      hotspot: output === 'cur' ? item.hotspot : null,
    }
  }

  function scheduleRedraw(): void {
    if (redrawTimer) clearTimeout(redrawTimer)
    redrawTimer = setTimeout(() => {
      redrawTimer = null
      const item = current
      if (item && !item.icon && (!item.result || item.dirty)) void run(item)
    }, REDRAW_DELAY)
  }

  async function run(item: Item): Promise<void> {
    if (item.icon) return
    if (output !== 'favicon' && checked.length === 0) {
      item.result = null
      item.dirty = false
      return
    }
    if (busy) {
      // Redrawn once the running job is done.
      scheduleRedraw()
      return
    }
    item.busy = true
    item.cancelling = false
    item.error = null
    item.dirty = false
    item.progress = 0
    const jobId = ipc.newJobId('ico-generator')
    item.jobId = jobId
    try {
      const result = await ipc.icoGenerate(jobId, item.info.path, params(item))
      if (cancelledJobIds.has(jobId)) item.error = { code: 'cancelled', message: 'cancelled' }
      else item.result = result
    } catch (e) {
      item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
    // Settings changed while it was drawing.
    if (item.dirty) scheduleRedraw()
  }

  function cancelJobs(): void {
    for (const item of items) {
      if (!item.busy || !item.jobId || item.cancelling) continue
      item.cancelling = true
      cancelledJobIds.add(item.jobId)
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  // ---- saving (same flow as the other tools) -------------------------------------

  /** What Save writes for an item: its icon, or the image picked inside an icon. */
  function staged(item: Item): { path: string; size: number } | null {
    if (item.icon) {
      const e = item.entries?.[item.entry]
      return e ? { path: e.path, size: e.width } : null
    }
    return item.result && !item.dirty ? { path: item.result.path, size: item.result.width ?? 0 } : null
  }

  async function saveFile(item: Item, file: { path: string; size: number }, quiet = false): Promise<string | null> {
    const isCurrent = () => items.includes(item) && !item.busy && staged(item)?.path === file.path
    const args = { staged: file.path, source: item.info.path, tool: 'ico-generator' as const, width: file.size, height: file.size, overwrite: false }
    try {
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await ask(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      if (isCurrent()) item.savedPath = outcome.path
      if (!quiet) toast(t('result.saved', { path: outcome.path }))
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveGenerated(item: Item, result: IcoResult, dest: string | null, quiet = false): Promise<string | null> {
    if (item.result?.path !== result.path || item.dirty || item.busy) return null
    const args = { staged: result.path, source: item.info.path, previews: result.previews, dest, overwrite: false }
    try {
      let outcome = await ipc.saveIcoBundle(args)
      if (outcome.kind === 'exists') {
        const yes = await ask(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return null
        outcome = await ipc.saveIcoBundle({ ...args, overwrite: true })
      }
      if (item.result?.path === result.path && !item.dirty) item.savedPath = outcome.path
      if (!quiet) toast(t('ico.savedBundle', { n: result.previews.length + 1, name: fileName(outcome.path) }))
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.icon) {
      const result = item.busy ? null : item.result
      return result ? saveGenerated(item, result, null, quiet) : null
    }
    const file = item.busy ? null : staged(item)
    return file ? saveFile(item, file, quiet) : null
  }

  async function saveAs(item: Item): Promise<void> {
    const file = item.busy ? null : staged(item)
    if (!file) return
    const generated = item.icon ? null : item.result
    const ext = file.path.split('.').pop() ?? 'ico'
    const stem = item.info.name.replace(/\.[^.]+$/, '')
    const name = item.icon ? `${stem}_${file.size}.${ext}` : output === 'favicon' ? `${stem}_favicon.zip` : `${stem}.${ext}`
    const dest = await save({ defaultPath: name, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!dest) return
    if (!item.icon) {
      if (generated) await saveGenerated(item, generated, dest)
      return
    }
    try {
      const path = await ipc.saveResultTo(file.path, dest)
      item.savedPath = path
      toast(t('result.saved', { path }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** Every result; inside an icon, every image in it. */
  async function saveAll(): Promise<void> {
    if (busy) return
    let last: string | null = null
    for (const item of items) {
      if (item.icon) {
        for (const e of item.entries ?? []) last = (await saveFile(item, { path: e.path, size: e.width }, true)) ?? last
      } else {
        last = (await saveItem(item, true)) ?? last
      }
    }
    if (last) {
      toast(t('result.saved', { path: last }))
      if (app.settings?.output.openFolderAfterSaveAll) void showInFolder(last)
    }
  }

  async function showInFolder(path: string): Promise<void> {
    try {
      await revealItemInDir(path)
    } catch {
      toast(t('error.revealFile'))
    }
  }

  async function copy(item: Item): Promise<void> {
    const file = item.busy ? null : staged(item)
    if (!file) return
    try {
      await ipc.copyImageToClipboard(file.path)
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function stopDrag(pointerId?: number): void {
    if (!dragStart || (pointerId !== undefined && dragStart.pointerId !== pointerId)) return
    const { button, pointerId: capturedId } = dragStart
    dragStart = null
    if (button.hasPointerCapture(capturedId)) button.releasePointerCapture(capturedId)
  }

  function startDrag(e: PointerEvent, path: string): void {
    if (e.button !== 0 || e.pointerType !== 'mouse') return
    e.preventDefault()
    stopDrag()
    const button = e.currentTarget as HTMLButtonElement
    button.setPointerCapture(e.pointerId)
    dragStart = { x: e.clientX, y: e.clientY, path, pointerId: e.pointerId, button }
  }

  function moveDrag(e: PointerEvent): void {
    if (!dragStart || e.pointerId !== dragStart.pointerId) return
    if (!(e.buttons & 1)) {
      stopDrag(e.pointerId)
      return
    }
    if (Math.hypot(e.clientX - dragStart.x, e.clientY - dragStart.y) < 5) return
    const path = dragStart.path
    stopDrag(e.pointerId)
    ipc.beginDrag(path).catch((error) => toast(errorText(ipc.asMoryError(error))))
  }

  function onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'back' && busy) {
      cancelJobs()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    if (item && e.key === 'Enter' && !e.ctrlKey && !e.altKey) {
      void run(item)
      e.preventDefault()
      return
    }
    switch (action) {
      case 'save':
        if (item) void saveItem(item)
        break
      case 'saveAs':
        if (item) void saveAs(item)
        break
      case 'saveAll':
        void saveAll()
        break
      case 'copy':
        if (item) void copy(item)
        break
      default:
        return
    }
    e.preventDefault()
  }

  function select(i: number): void {
    selected = i
    const item = items[i]
    if (item && !item.icon && (!item.result || item.dirty)) scheduleRedraw()
  }

  function removeItem(i: number): void {
    if (busy) return
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }

  const filterOptions = $derived([
    { value: 'lanczos' as ResampleFilter, label: t('ico.filter.lanczos') },
    { value: 'nearest' as ResampleFilter, label: t('ico.filter.nearest') },
  ])
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

{#snippet strip(tiles: { size: number; path: string }[], tone: 'light' | 'dark', selectedIndex: number | null)}
  <div class="strip {tone}">
    {#each tiles as tile, i (tile.path)}
      <button
        class="tile"
        class:picked={selectedIndex === i}
        data-ico-size={tile.size}
        onclick={() => { if (current?.icon) current.entry = i }}
      >
        <img src={ipc.fileUrl(tile.path)} alt="" style:width="{tile.size / dpr}px" style:height="{tile.size / dpr}px" />
        <span class="size">{tile.size}</span>
      </button>
    {/each}
  </div>
{/snippet}

<div class="tool">
  <!-- file list -->
  <aside class="files">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => select(i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" />
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.icon}
                <span class="muted">{t('ico.images', { n: item.entries?.length ?? 0 })}</span>
              {:else if item.info.width}
                <span class="muted">{item.info.width} × {item.info.height}</span>
              {:else}
                <span class="muted">SVG</span>
              {/if}
            </span>
          </span>
          {#if item.busy}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- preview -->
  <main class="preview">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else if current.icon}
      {#if current.entries}
        {@const tiles = current.entries.map((e) => ({ size: e.width, path: e.path }))}
        <div class="sheet">
          <p class="small muted">{t('ico.pickImage')}</p>
          {@render strip(tiles, 'light', current.entry)}
          {@render strip(tiles, 'dark', current.entry)}
        </div>
      {/if}
    {:else if current.result}
      <div class="sheet">
        <!-- The hotspot first: the strips below can be taller than the window. -->
        {#if output === 'cur' && largest}
          <p class="small muted">{t('ico.hotspotTip')}</p>
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div class="hotspot-box" onclick={setHotspot}>
            <img src={ipc.fileUrl(largest.path)} alt="" />
            <span class="hotspot" style:left="{(current.hotspot?.x ?? 0) * 100}%" style:top="{(current.hotspot?.y ?? 0) * 100}%"></span>
          </div>
        {/if}
        <p class="small muted">{t('ico.realSize')}</p>
        {@render strip(current.result.previews, 'light', null)}
        {@render strip(current.result.previews, 'dark', null)}
      </div>
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel">
    {#if current && current.icon}
      {#if entry}
        <p class="small">
          {t('ico.entry', { w: entry.width, h: entry.height, storage: entry.png ? 'PNG' : 'BMP' })}
          {#if entry.hotspot}· {t('ico.entryHotspot', { x: entry.hotspot[0], y: entry.hotspot[1] })}
          {:else if entry.bitsPerPixel}· {t('ico.entryDepth', { bits: entry.bitsPerPixel })}{/if}
        </p>
        <div class="actions">
          <button class="btn primary" onclick={() => saveItem(current)}>{t('ico.savePng')} <kbd>Ctrl+S</kbd></button>
          <button class="btn" onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
          <button class="btn" onclick={() => copy(current)}>{t('action.copy')} <kbd>Ctrl+C</kbd></button>
          <button class="btn drag-file" onpointerdown={(e) => startDrag(e, entry.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
          {#if current.savedPath}
            <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
          {/if}
          <button class="btn" onclick={saveAll}>{t('ico.saveAllImages')} <kbd>Ctrl+Alt+S</kbd></button>
        </div>
      {/if}
    {:else if current}
      <div class="field-row">
        <span class="label">{t('ico.output')}</span>
        <Dropdown
          label={t('ico.output')}
          value={output}
          disabled={busy}
          options={[
            { value: 'ico', label: t('ico.output.ico') },
            { value: 'cur', label: t('ico.output.cur') },
            { value: 'favicon', label: t('ico.output.favicon') },
          ]}
          onChange={setOutput}
        />
      </div>

      {#if output === 'favicon'}
        <p class="small muted">{t('ico.faviconTip')}</p>
      {:else}
        <div class="presets">
          <span class="label">{t('ico.sizes')}</span>
          <button class="btn ghost" onclick={() => preset('windows')}>{t('ico.preset.windows')}</button>
          <button class="btn ghost" onclick={() => preset('favicon')}>{t('ico.preset.favicon')}</button>
          <button class="btn ghost" onclick={() => preset('all')}>{t('ico.preset.all')}</button>
        </div>
      {/if}

      <div class="sizes">
        {#each rows as size (size)}
          <div class="size-row">
            {#if output === 'favicon'}
              <span class="size-label">{size}</span>
            {:else}
              <label class="check size-label">
                <input type="checkbox" checked={checked.includes(size)} onchange={(e) => toggleSize(size, e.currentTarget.checked)} />
                {size}
              </label>
            {/if}
            <Dropdown label={t('ico.filter', { size })} value={filters[size] ?? 'lanczos'} options={filterOptions} onChange={(f) => setFilter(size, f)} />
            {#if current.own[size]}
              <span class="own" title={current.own[size]}>{fileName(current.own[size]!)}</span>
              <button class="btn ghost x" title={t('ico.ownClear')} onclick={() => setOwn(current, size, null)}>×</button>
            {:else}
              <button class="btn ghost" title={t('ico.ownTip')} onclick={() => pickOwn(size)}>{t('ico.own')}</button>
            {/if}
          </div>
        {/each}
      </div>

      <label class="check">
        <input type="checkbox" bind:checked={allPng} onchange={changed} />
        {t('ico.allPng')}
      </label>

      {#if activeJob}
        <JobProgress fileName={activeJob.info.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {:else if output !== 'favicon' && checked.length === 0}
        <p class="small muted">{t('ico.noSizes')}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <span>{t('ico.resultSize', { n: current.result.previews.length, size: formatBytes(current.result.bytes) })}</span>
          <span class="small muted">{t('ico.saveIncludesPngs')}</span>
          <div class="actions">
            <button class="btn primary" disabled={current.busy || current.dirty} onclick={() => saveItem(current)}>{t('action.save')} <kbd>Ctrl+S</kbd></button>
            <button class="btn" disabled={current.busy || current.dirty} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={current.busy || current.dirty} onclick={() => copy(current)}>{t('action.copy')} <kbd>Ctrl+C</kbd></button>
            <button class="btn drag-file" disabled={current.busy || current.dirty} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" disabled={busy} onclick={saveAll}>{t('action.saveAll')} <kbd>Ctrl+Alt+S</kbd></button>
            {/if}
          </div>
        </div>
      {/if}
    {/if}
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 240px 1fr 320px;
    height: 100%;
    min-height: 0;
  }

  .files {
    overflow: auto;
    padding: 10px;
    border-inline-end: 1px solid var(--border-1);
  }

  .file {
    position: relative;
    display: flex;
    align-items: center;
    margin-bottom: 6px;
    border-radius: var(--r-md);
    border: 1px solid transparent;
  }

  .file.active {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .pick {
    position: relative;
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
    object-fit: contain;
    border-radius: var(--r-sm);
    background: var(--surface-2);
  }

  .meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .fname,
  .status {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fname {
    font-size: var(--fs-sm);
  }

  .bar {
    position: absolute;
    left: 6px;
    right: 6px;
    bottom: 2px;
    height: 2px;
    background: linear-gradient(to right, var(--accent) var(--p), var(--border-1) var(--p));
  }

  .x {
    height: 26px;
    padding: 0 8px;
  }

  .preview {
    display: grid;
    min-width: 0;
    min-height: 0;
    overflow: auto;
  }

  .empty {
    align-self: center;
    justify-self: center;
    max-width: 280px;
    text-align: center;
  }

  .sheet {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 20px;
  }

  .strip {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 20px;
    padding: 16px;
    border-radius: var(--r-md);
  }

  /* Fixed, not themed: how Explorer and the taskbar show the icon. */
  .strip.light {
    background: var(--ico-preview-light);
    color: var(--ico-preview-light-text);
  }

  .strip.dark {
    background: var(--ico-preview-dark);
    color: var(--ico-preview-dark-text);
  }

  .tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 4px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    background: none;
    color: inherit;
    cursor: default;
  }

  .tile.picked {
    border-color: var(--accent);
  }

  .tile img {
    display: block;
  }

  .size {
    font-size: var(--fs-2xs);
    font-variant-numeric: tabular-nums;
  }

  .hotspot-box {
    position: relative;
    width: 256px;
    height: 256px;
    border: 1px solid var(--border-2);
    cursor: crosshair;
  }

  .hotspot-box img {
    width: 100%;
    height: 100%;
    image-rendering: pixelated;
  }

  .hotspot {
    position: absolute;
    width: 11px;
    height: 11px;
    margin: -5px 0 0 -5px;
    border: 2px solid var(--accent);
    border-radius: var(--r-pill);
    pointer-events: none;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    padding: 16px;
    border-inline-start: 1px solid var(--border-1);
    background: var(--panel);
  }

  /* A long panel scrolls; its rows must not shrink to fit instead. */
  .panel > :global(*) {
    flex-shrink: 0;
  }

  .field-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .presets {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .presets .label {
    margin-inline-end: auto;
  }

  .sizes {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .size-row {
    display: grid;
    grid-template-columns: 64px 1fr auto auto;
    align-items: center;
    gap: 6px;
  }

  .size-label {
    font-variant-numeric: tabular-nums;
  }

  .own {
    max-width: 80px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-xs);
  }

  label.check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  .result {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 12px;
    border-top: 1px solid var(--border-1);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file { cursor: grab; }
</style>
