<!--
  Converter (docs/tools/converter.md): 10a pictures (built in), 10b video,
  audio and animations (FFmpeg pack; GIF ↔ WebP and frames built in), 10c
  documents (LibreOffice pack) and PDF / XPS pages (MuPDF pack).

    file list (left) · the original or the result (center) · target format and its options (right)

  The formats a file converts into, and the pack each needs, come from Rust
  (`convert_targets`), so the panel only offers real pairs, and only those of
  the selected file: a picture is never offered audio formats because an MP3
  sits in the list too (author, 2026-11-01). Many files → one format:
  "Convert all"; a file that cannot become it is left as it is.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import Dropdown from '../../lib/components/Dropdown.svelte'
  import ColorButton from '../../lib/components/ColorButton.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import BatchBar from '../../lib/components/BatchBar.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import PackBundle from '../../lib/components/PackBundle.svelte'
  import { bundleOf } from '../../lib/stores/packs.svelte'
  import { Batch, batchPrefs, type Outcome } from '../../lib/batch.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, keyLabel } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type {
    ConvertParams,
    ConvertTarget,
    DdsFormat,
    FileInfo,
    FormatGroup,
    GifDither,
    MoryError,
    StagedResult,
    SvgMode,
  } from '../../lib/types'

  interface Item {
    info: FileInfo
    targets: ConvertTarget[]
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  /** What the WebView can show or play; the rest gets a card. */
  const PICTURES = ['png', 'jpg', 'jpeg', 'jfif', 'webp', 'avif', 'gif', 'bmp', 'ico', 'svg']
  const VIDEOS = ['mp4', 'm4v', 'webm', 'mov']
  const SOUNDS = ['mp3', 'm4a', 'aac', 'ogg', 'opus', 'flac', 'wav']
  /** Shown by WebView2's own viewer. */
  const PAGES = ['pdf', 'html', 'htm', 'txt']
  /** Audio formats without a bit rate. */
  const LOSSLESS_AUDIO = ['flac', 'wav', 'aiff']
  const KBPS = ['96', '128', '160', '192', '256', '320'] as const

  let items = $state<Item[]>([])
  let order = $state<FormatGroup[]>([])
  /** Installed packs; null until known. */
  let installed = $state<Set<string> | null>(null)
  let selected = $state(0)
  let target = $state('png')
  let showResult = $state(true)
  let fromText = $state('')
  let toText = $state('')
  let params = $state<ConvertParams>({
    // Pictures are always written at full quality: no slider (author, 2026-10-29).
    jpegQuality: 100,
    background: [255, 255, 255],
    webpLossless: false,
    webpQuality: 100,
    avifQuality: 100,
    avifSpeed: 6,
    ddsFormat: 'bc7',
    ddsMipmaps: true,
    svgScale: 1,
    videoQuality: 80,
    remux: true,
    audioKbps: 192,
    animFps: 15,
    animWidth: 480,
    gifDither: 'sierra',
    loopForever: true,
    everyNth: 1,
    startMs: null,
    endMs: null,
    framesFps: 12,
    cpuOnly: false,
    pdfDpi: 150,
    svgMode: 'embed',
  })
  let batch = $state<Batch | null>(null)
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const batchRunning = $derived(batch !== null && !batch.finished)
  const busy = $derived(activeJob !== undefined || batchRunning)
  /** Groups of formats the selected file converts into, in Rust's order. */
  const groups = $derived.by(() => {
    const out: { group: string; formats: string[] }[] = []
    if (!current) return out
    for (const { format, group } of order) {
      if (!current.targets.some((x) => x.format === format)) continue
      const g = out.find((x) => x.group === group) ?? out[out.push({ group, formats: [] }) - 1]!
      g.formats.push(format)
    }
    return out
  })
  const groupOf = (format: string) => order.find((f) => f.format === format)?.group ?? 'image'
  const kind = $derived(groupOf(target))
  const chosen = $derived(current?.targets.find((x) => x.format === target) ?? null)
  const missing = $derived(installed ? (chosen?.packs ?? []).filter((p) => !installed!.has(p)) : [])
  const blocked = $derived(missing.length > 0)
  /** Pages rendered by MuPDF: the DPI applies. */
  const pages = $derived(!!chosen?.packs.includes('mupdf') && (target === 'png' || target === 'jpg'))
  const fromMedia = $derived(current ? current.info.kind === 'video' || current.info.kind === 'audio' : false)
  const fromMoving = $derived(current ? fromMedia || current.info.kind === 'animated' || current.info.ext === 'webp' : false)
  const fromZip = $derived(current?.info.ext === 'zip')
  const hasSvg = $derived(items.some((i) => i.info.ext === 'svg'))
  const backgroundHex = $derived('#' + params.background.map((v) => v.toString(16).padStart(2, '0')).join(''))
  const shown = $derived.by(() => {
    if (!current) return null
    // Many pages come back as a zip: the result's own extension decides.
    if (showResult && current.result) return { path: current.result.path, ext: current.result.path.split('.').pop()!.toLowerCase() }
    return { path: current.info.path, ext: current.info.ext }
  })

  // ---- intake -----------------------------------------------------------------

  async function add(files: FileInfo[]): Promise<void> {
    for (const info of files) {
      const targets = await ipc.convertTargets(info.ext)
      if (targets.length === 0) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({ info, targets, result: null, savedPath: null, error: null, busy: false, cancelling: false, jobId: null, progress: 0 })
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
  }

  // Selecting a file that cannot become the chosen format switches to the
  // first format it can; a format it shares with the previous file stays.
  $effect(() => {
    const file = current
    if (!file || file.targets.some((x) => x.format === target)) return
    const first = order.find((f) => file.targets.some((x) => x.format === f.format))
    if (first) target = first.format
  })

  async function loadPacks(): Promise<void> {
    try {
      installed = new Set((await ipc.listPacks()).filter((p) => p.installed).map((p) => p.id))
    } catch {
      installed = null
    }
  }

  onMount(() => {
    void ipc.convertFormats().then(async (list) => {
      order = list
      await add(takePending())
    })
    void loadPacks()
    const offFiles = onFiles((files) => void add(files))
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      stopAll()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  /** Any setting change makes the existing results stale. */
  function changed(): void {
    for (const item of items) {
      if (item.busy) continue
      item.result = null
      item.savedPath = null
      item.error = null
    }
  }

  function setTarget(f: string): void {
    target = f
    changed()
  }

  function setNumber(e: Event, min: number, max: number, apply: (v: number) => void): void {
    const v = evalNumber((e.currentTarget as HTMLInputElement).value)
    if (Number.isFinite(v)) apply(Math.min(max, Math.max(min, v)))
    changed()
  }

  function setBackground(hex: string): void {
    const n = parseInt(hex.slice(1), 16)
    params.background = [(n >> 16) & 255, (n >> 8) & 255, n & 255]
    changed()
  }

  /** "1:30", "90", "12.5" → ms; empty → whole file. */
  function parseTime(text: string): number | null {
    const s = text.trim()
    if (!s) return null
    const parts = s.split(':').map((p) => Number(p.replace(',', '.')))
    if (parts.some((p) => !Number.isFinite(p) || p < 0)) return null
    return Math.round(parts.reduce((acc, p) => acc * 60 + p, 0) * 1000)
  }

  function setRange(): void {
    params.startMs = parseTime(fromText)
    params.endMs = parseTime(toText)
    changed()
  }

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (busy || blocked) return
    await work(item)
  }

  /** One file, whatever else runs: the batch queue runs several at once. */
  async function work(item: Item): Promise<void> {
    if (!item.targets.some((x) => x.format === target)) {
      item.error = { code: 'unsupported', message: target }
      return
    }
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('converter')
    item.jobId = jobId
    try {
      const result = await ipc.convertFile(jobId, item.info.path, target, $state.snapshot(params))
      if (cancelledJobIds.has(jobId)) item.error = { code: 'cancelled', message: 'cancelled' }
      else {
        item.result = result
        showResult = true
      }
    } catch (e) {
      const error = ipc.asMoryError(e)
      if (error.code === 'packMissing') void loadPacks()
      item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : error
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
  }

  /** How a finished work() went, for the batch report. */
  function outcomeOf(item: Item): Outcome {
    if (item.result) return { kind: 'done', bytesIn: item.info.bytes, bytesOut: item.result.bytes }
    const error = item.error
    if (!error || error.code === 'cancelled') return { kind: 'cancelled' }
    if (error.code === 'noGain') return { kind: 'skipped', reason: error }
    return { kind: 'failed', error }
  }

  /** Every file not done yet through the batch queue (Phase 12). */
  async function runAll(): Promise<void> {
    if (busy) return
    const queue = new Batch('converter', cancelJobs)
    batch = queue
    await queue.run(
      items
        .filter((item) => !item.result && item.targets.some((x) => x.format === target))
        .map((item) => ({
          name: item.info.name,
          path: item.info.path,
          target: target,
          run: async (): Promise<Outcome> => {
            await work(item)
            const outcome = outcomeOf(item)
            if (outcome.kind === 'done' && batchPrefs.saveAsDone) await saveItem(item, true, true)
            return outcome
          },
        })),
    )
  }

  function stopAll(): void {
    if (batch && !batch.finished) batch.cancel()
    else cancelJobs()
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

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && !item.busy && item.result === result
  }

  async function saveItem(item: Item, quiet = false, unattended = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
    const args = { staged: result.path, source: item.info.path, tool: 'converter' as const, width: result.width, height: result.height, overwrite: false, unattended }
    try {
      let outcome = await ipc.saveResult(args)
      if (!isCurrentResult(item, result)) return null
      if (outcome.kind === 'exists') {
        const yes = await confirm(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes || !isCurrentResult(item, result)) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      if (!isCurrentResult(item, result)) return null
      item.savedPath = outcome.path
      if (!quiet) toastSaved(outcome.path)
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveAs(item: Item): Promise<void> {
    if (!item.result || item.busy) return
    const result = item.result
    const ext = result.path.split('.').pop() ?? target
    const dest = await save({ defaultPath: item.info.name.replace(/\.[^.]+$/, `.${ext}`), filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!dest || !isCurrentResult(item, result)) return
    try {
      const path = await ipc.saveResultTo(result.path, dest)
      if (!isCurrentResult(item, result)) return
      item.savedPath = path
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAll(): Promise<void> {
    if (busy) return
    let last: string | null = null
    for (const item of items) last = (await saveItem(item, true)) ?? last
    if (last) {
      toastSaved(last)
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
    if (!item.result || item.busy) return
    try {
      await ipc.copyImageToClipboard(item.result.path)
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

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen()) return
    if (e.defaultPrevented || isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'back' && busy) {
      stopAll()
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

  function removeItem(i: number): void {
    if (busy) return
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

{#snippet slider(label: string, value: number, min: number, max: number, apply: (v: number) => void)}
  <label class="field-row">
    <span class="row-head small">{label} <span class="mono">{value}</span></span>
    <input type="range" {min} {max} step="1" {value} disabled={busy}
      oninput={(e) => { apply(e.currentTarget.valueAsNumber); changed() }} />
  </label>
{/snippet}

{#snippet number(label: string, value: number, min: number, max: number, apply: (v: number) => void)}
  <label class="field-row">
    <span class="small">{label}</span>
    <input class="field" type="text" inputmode="decimal" use:numeric {min} {max} {value} disabled={busy}
      onchange={(e) => setNumber(e, min, max, apply)} />
  </label>
{/snippet}

<div class="tool">
  <!-- files -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)}>
          {#if PICTURES.includes(item.info.ext)}
            <img src={ipc.fileUrl(item.info.path)} alt="" loading="lazy" decoding="async" />
          {:else}
            <span class="thumb">{item.info.ext.toUpperCase()}</span>
          {/if}
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.result}
                → {target.toUpperCase()} · {formatBytes(item.result.bytes)}
              {:else if !item.targets.some((x) => x.format === target)}
                <span class="muted">{t('convert.notTo', { format: target.toUpperCase() })}</span>
              {:else}
                <span class="muted">{item.info.ext.toUpperCase()} · {formatBytes(item.info.bytes)}</span>
              {/if}
            </span>
          </span>
          {#if item.busy}<SawBar fraction={item.progress} />{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- original or result -->
  <main class="preview well">
    {#if !current || !shown}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      {#if current.result}
        <div class="switch" role="group">
          <button class="btn" aria-pressed={!showResult} onclick={() => (showResult = false)}>{t('convert.original')}</button>
          <button class="btn" aria-pressed={showResult} onclick={() => (showResult = true)}>{t('convert.result')}</button>
        </div>
      {/if}
      {#key shown.path}
        {#if PICTURES.includes(shown.ext)}
          <img class="picture" src={ipc.fileUrl(shown.path)} alt="" />
        {:else if VIDEOS.includes(shown.ext)}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video class="picture" src={ipc.fileUrl(shown.path)} controls></video>
        {:else if PAGES.includes(shown.ext)}
          <iframe class="picture page" src={ipc.fileUrl(shown.path)} title={current.info.name}></iframe>
        {:else if SOUNDS.includes(shown.ext)}
          <div class="card plate">
            <span class="big">{shown.ext.toUpperCase()}</span>
            <audio src={ipc.fileUrl(shown.path)} controls></audio>
          </div>
        {:else}
          <div class="card plate">
            <span class="big">{shown.ext.toUpperCase()}</span>
            <span class="muted small">{t('convert.noPreview')}</span>
          </div>
        {/if}
      {/key}
    {/if}
  </main>

  <!-- target and options -->
  <aside class="panel plate rusted beam-l">
    {#if current}
      <span class="label">{t('convert.to')}</span>
      {#each groups as g (g.group)}
        <div class="group">
          <span class="small muted">{t(`convert.group.${g.group}`)}</span>
          <div class="formats">
            {#each g.formats as f (f)}
              <button class="btn chip" aria-pressed={f === target} disabled={busy} onclick={() => setTarget(f)}>{f === 'zip' ? t('convert.framesChip') : f.toUpperCase()}</button>
            {/each}
          </div>
        </div>
      {/each}

      {#if blocked}
        <p class="small">{t('convert.needsPacks')}</p>
        {#each [...new Set(missing.map(bundleOf))] as id (id)}
          <PackBundle {id} onChange={() => void loadPacks()} />
        {/each}
      {/if}
      {#if target === 'svg' && current.info.kind !== 'vector' && !chosen?.packs.length}
        <Dropdown
          label={t('convert.svgMode')}
          value={params.svgMode}
          disabled={busy}
          options={(['embed', 'trace'] as SvgMode[]).map((m) => ({ value: m, label: t(`convert.svgMode.${m}`) }))}
          onChange={(v) => { params.svgMode = v; changed() }}
        />
      {/if}
      {#if pages}
        <p class="small muted">{t('convert.pagesTip')}</p>
        {@render number(t('convert.dpi'), params.pdfDpi, 36, 600, (v) => (params.pdfDpi = Math.round(v)))}
      {/if}

      <!-- pictures (10a) -->
      {#if target === 'webp'}
        <label class="check"><input type="checkbox" bind:checked={params.webpLossless} disabled={busy} onchange={changed} /> {t('convert.lossless')}</label>
      {:else if target === 'avif'}
        {@render slider(t('convert.speed'), params.avifSpeed, 1, 10, (v) => (params.avifSpeed = v))}
      {:else if target === 'dds'}
        <Dropdown
          label={t('convert.ddsFormat')}
          value={params.ddsFormat}
          disabled={busy}
          options={(['bc7', 'bc3', 'bc1', 'rgba'] as DdsFormat[]).map((f) => ({ value: f, label: t(`convert.dds.${f}`) }))}
          onChange={(v) => { params.ddsFormat = v; changed() }}
        />
        <label class="check"><input type="checkbox" bind:checked={params.ddsMipmaps} disabled={busy} onchange={changed} /> {t('convert.mipmaps')}</label>
      {/if}
      {#if target === 'jpg' || target === 'hdr'}
        <ColorButton value={backgroundHex} label={t('convert.background')} disabled={busy} live={false} onChange={setBackground} />
      {/if}
      {#if hasSvg && kind === 'image'}
        {@render number(t('convert.svgScale'), params.svgScale, 0.01, 64, (v) => (params.svgScale = v))}
      {/if}

      <!-- moving pictures out of video: GIF / WebP -->
      {#if fromMedia && (target === 'gif' || target === 'webp')}
        <div class="row">
          {@render number(t('convert.fps'), params.animFps, 1, 50, (v) => (params.animFps = v))}
          {@render number(t('convert.width'), params.animWidth, 0, 4096, (v) => (params.animWidth = Math.round(v)))}
        </div>
      {/if}
      {#if fromMedia && target === 'gif'}
        <Dropdown
          label={t('convert.dither')}
          value={params.gifDither}
          disabled={busy}
          options={(['sierra', 'bayer', 'floyd-steinberg', 'none'] as GifDither[]).map((d) => ({ value: d, label: t(`convert.dither.${d}`) }))}
          onChange={(v) => { params.gifDither = v; changed() }}
        />
      {/if}
      {#if (target === 'gif' || target === 'webp') && fromMoving}
        <label class="check"><input type="checkbox" bind:checked={params.loopForever} disabled={busy} onchange={changed} /> {t('convert.loop')}</label>
      {/if}
      {#if target === 'zip'}
        {@render number(t('convert.everyNth'), params.everyNth, 1, 1000, (v) => (params.everyNth = Math.round(v)))}
      {/if}
      {#if fromZip}
        {@render number(t('convert.framesFps'), params.framesFps, 0.5, 120, (v) => (params.framesFps = v))}
      {/if}

      <!-- video and audio -->
      {#if kind === 'video'}
        {@render slider(t('convert.videoQuality'), params.videoQuality, 0, 100, (v) => (params.videoQuality = v))}
      {/if}
      {#if kind === 'video' || kind === 'audio'}
        {#if !(kind === 'audio' && LOSSLESS_AUDIO.includes(target))}
          <div class="field-row">
            <span class="small">{t('convert.audioKbps')}</span>
            <Dropdown
              label={t('convert.audioKbps')}
              value={String(params.audioKbps) as (typeof KBPS)[number]}
              disabled={busy}
              options={KBPS.map((k) => ({ value: k, label: `${k} kbit/s` }))}
              onChange={(v) => { params.audioKbps = Number(v); changed() }}
            />
          </div>
        {/if}
        {#if fromMedia}
          <label class="check"><input type="checkbox" bind:checked={params.remux} disabled={busy} onchange={changed} /> {t('convert.remux')}</label>
        {/if}
        {#if kind === 'video'}
          <label class="check"><input type="checkbox" bind:checked={params.cpuOnly} disabled={busy} onchange={changed} /> {t('convert.cpuOnly')}</label>
        {/if}
      {/if}
      {#if fromMoving && (kind !== 'image' || target === 'gif' || target === 'webp')}
        <div class="row">
          <label class="field-row">
            <span class="small">{t('convert.from')}</span>
            <input class="field" type="text" placeholder="0:00" bind:value={fromText} disabled={busy} onchange={setRange} />
          </label>
          <label class="field-row">
            <span class="small">{t('convert.until')}</span>
            <input class="field" type="text" placeholder={t('convert.end')} bind:value={toText} disabled={busy} onchange={setRange} />
          </label>
        </div>
      {/if}

      <button class="btn primary run" title={t('convert.runTip')} disabled={busy || blocked || !current.targets.some((x) => x.format === target)} onclick={() => run(current)}>
        {t('convert.run', { format: target === 'zip' ? t('convert.framesChip') : target.toUpperCase() })}
      </button>
      {#if items.length > 1}
        <button class="btn" disabled={busy || blocked} onclick={runAll}>{t('convert.runAll')}</button>
      {/if}

      {#if items.length > 1 || batch}
        <BatchBar {batch} onClose={() => (batch = null)} />
      {/if}
      {#if activeJob && !batchRunning}
        <JobProgress fileName={activeJob.info.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}
      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <span>
            {#if current.result.width}
              {t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}
            {:else}
              {formatBytes(current.result.bytes)}
            {/if}
          </span>
          <div class="actions">
            <button class="btn primary" disabled={current.busy} onclick={() => saveItem(current)} title={keyLabel('Ctrl+S')}>{t('action.save')}</button>
            <button class="btn" disabled={current.busy} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={current.busy} onclick={() => copy(current)} title={keyLabel('Ctrl+C')}>{t('action.copy')}</button>
            <button class="btn drag-file" disabled={current.busy} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" disabled={busy} onclick={saveAll} title={keyLabel('Ctrl+Alt+S')}>{t('action.saveAll')}</button>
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
    grid-template-columns: 240px 1fr 300px;
    height: 100%;
    min-height: 0;
  }

  .files {
    overflow: auto;
    padding: 6px;
  }

  .file {
    position: relative;
    display: flex;
    align-items: center;
    margin-bottom: 2px;
  }

  /* The playing track of a 2000s playlist: brighter row, lit marker. */
  .file.active {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
    color: var(--text-bright);
  }

  .pick {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    padding: 6px 6px 12px;
    border: 0;
    background: none;
    text-align: start;
    cursor: pointer;
  }

  .pick img,
  .thumb {
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .thumb {
    display: grid;
    place-items: center;
    font-size: var(--fs-2xs);
    color: var(--text-2);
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


  .x {
    height: 26px;
    padding: 0 8px;
  }

  .preview {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    min-width: 0;
    min-height: 0;
    padding: 16px;
  }

  .empty {
    margin: auto;
    max-width: 280px;
    text-align: center;
  }

  .switch {
    display: flex;
    gap: 2px;
  }

  .picture {
    flex: 1;
    min-height: 0;
    max-width: 100%;
    object-fit: contain;
  }

  .picture.page {
    width: 100%;
    border: 0;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    margin: auto;
    padding: 32px 40px;
  }

  /* The format stamped into the plate. */
  .big {
    font-size: var(--fs-xl);
    font-weight: 700;
    letter-spacing: var(--track-stamp);
    text-shadow: var(--stamp-shadow);
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    /* clear of the rust that creeps in from the plate\'s edge */
    padding: 24px 20px 20px;
  }

  .panel > :global(*) {
    flex-shrink: 0;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .formats {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 2px;
  }

  .chip {
    padding: 0 6px;
    font-size: var(--fs-sm);
  }

  /* A key alone in its group has room to stand clear of its rivets ("PNG frames"). */
  .chip:only-child {
    padding: 0 14px;
  }

  /* The chosen key stays down with a lit strip along its bottom. */
  .btn[aria-pressed='true'] {
    box-shadow: var(--pressed), inset 0 -3px 0 var(--hazard);
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 8px;
  }

  .field-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .field-row .field {
    width: 100%;
    min-width: 0;
  }

  .row-head {
    display: flex;
    justify-content: space-between;
  }

  .mono {
    font-variant-numeric: tabular-nums;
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
    /* an engraved groove across the plate */
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file { cursor: grab; }
</style>
