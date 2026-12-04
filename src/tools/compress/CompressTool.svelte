<!--
  Compress for images, video and audio (docs/tools/compress.md).

    file list with "before → after" (left) · before/after slider or player (center) · strength + advanced (right)

  A batch tool from day one: one set of settings for every file. Moving the
  strength slider throws away stale results and re-estimates the selected
  image 300 ms after the slider stops; video and audio take longer and run
  only on "Compress" / "Compress all" (Enter), through the FFmpeg pack.
  No undo (Q16): the tool does not edit, it produces files.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import CompareCanvas from '../../lib/components/CompareCanvas.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import BatchBar from '../../lib/components/BatchBar.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import CompareSlider from '../../lib/components/CompareSlider.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import PackBundle from '../../lib/components/PackBundle.svelte'
  import { Batch, batchPrefs, type Outcome } from '../../lib/batch.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, IS_MAC, isEditable, keyLabel } from '../../lib/keys'
  import { formatBytes, formatDelta, formatDuration } from '../../lib/format'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type {
    AudioMode,
    CompressDefaults,
    EncoderPreset,
    CompressParams,
    FileInfo,
    JpegSubsampling,
    MediaInfo,
    MoryError,
    StagedResult,
  } from '../../lib/types'

  type Format = keyof CompressDefaults

  interface Item {
    info: FileInfo
    /** Video and audio: what ffprobe saw; null until probed or without FFmpeg. */
    media: MediaInfo | null
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  const DEFAULT_STRENGTH = 40 // mirrors compress::DEFAULT_STRENGTH
  const ESTIMATE_DELAY_MS = 300
  const FORMAT_OF: Record<string, Format> = { png: 'png', jpg: 'jpeg', jpeg: 'jpeg', webp: 'webp', gif: 'gif' }
  const SUBSAMPLING: JpegSubsampling[] = ['s444', 's422', 's420']

  let items = $state<Item[]>([])
  let selected = $state(0)
  let strength = $state(DEFAULT_STRENGTH)
  let advanced = $state(false)
  let options = $state<CompressDefaults | null>(null)
  // Formats whose advanced fields the user touched; only those override.
  let custom = $state<Format[]>([])
  // Video and audio.
  let fitOn = $state(false)
  let fitMb = $state(10)
  let cpuOnly = $state(false)
  // Advanced video / audio (null = automatic).
  let preset = $state<EncoderPreset>('balanced')
  let maxKbps = $state<number | null>(null)
  let fpsLimit = $state<number | null>(null)
  let audioMode = $state<AudioMode>('auto')
  let audioKbps = $state<number | null>(null)
  let sampleRate = $state<number | null>(null)
  let channels = $state<number | null>(null)
  const PRESETS: EncoderPreset[] = ['fast', 'balanced', 'slow']
  const AUDIO_MODES: AudioMode[] = ['auto', 'copy', 'encode', 'remove']
  const SAMPLE_RATES = [48000, 44100, 32000, 22050]
  let ffmpegReady = $state<boolean | null>(null)
  let showAfter = $state(true)
  let batch = $state<Batch | null>(null)
  let estimateTimer: ReturnType<typeof setTimeout> | undefined
  // Bumped on every settings change; a job started under an older version
  // finished with stale settings and its result is dropped.
  let version = 0
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const batchRunning = $derived(batch !== null && !batch.finished)
  const busy = $derived(activeJob !== undefined || batchRunning)
  const hasAv = $derived(items.some(isAv))
  const formats = $derived([...new Set(items.map((item) => FORMAT_OF[item.info.ext.toLowerCase()]).filter((f) => f !== undefined))])
  const totals = $derived.by(() => {
    const done = items.filter((item) => item.result)
    return {
      count: done.length,
      before: done.reduce((sum, item) => sum + item.info.bytes, 0),
      after: done.reduce((sum, item) => sum + (item.result?.bytes ?? 0), 0),
    }
  })

  // ---- intake -----------------------------------------------------------------

  function isAv(item: Item): boolean {
    return item.info.kind === 'video' || item.info.kind === 'audio'
  }

  function add(files: FileInfo[]): void {
    for (const info of files) {
      if (!['image', 'animated', 'video', 'audio'].includes(info.kind)) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({
        info,
        media: null,
        result: null,
        savedPath: null,
        error: null,
        busy: false,
        cancelling: false,
        jobId: null,
        progress: 0,
      })
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
    if (items.some(isAv)) void probeAll()
    scheduleEstimate(0)
  }

  /** Checks the FFmpeg pack and reads duration and streams of new video/audio. */
  async function probeAll(): Promise<void> {
    try {
      ffmpegReady = !!(await ipc.listPacks()).find((p) => p.id === 'ffmpeg')?.installed
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return
    }
    if (!ffmpegReady) return
    for (const item of items) {
      if (!isAv(item) || item.media) continue
      try {
        item.media = await ipc.probeMedia(item.info.path)
      } catch (e) {
        item.error = ipc.asMoryError(e)
      }
    }
  }

  function mediaLine(m: MediaInfo): string {
    const parts = [formatDuration(m.durationMs)]
    if (m.video) parts.push(`${m.video.width}×${m.video.height}`, m.video.codec)
    if (m.audio) parts.push(m.audio.codec)
    return parts.join(' · ')
  }

  onMount(() => {
    add(takePending())
    const offFiles = onFiles(add)
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      clearTimeout(estimateTimer)
      stopAll()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- settings ----------------------------------------------------------------

  function params(): CompressParams {
    const pick = <F extends Format>(f: F) => (advanced && options && custom.includes(f) ? options[f] : null)
    return {
      strength,
      png: pick('png'),
      jpeg: pick('jpeg'),
      webp: pick('webp'),
      gif: pick('gif'),
      av: {
        targetMb: fitOn && fitMb > 0 ? fitMb : null,
        cpuOnly,
        ...(advanced
          ? { preset, maxKbps, fps: fpsLimit, audio: audioMode, audioKbps: audioMode === 'encode' ? audioKbps : null, sampleRate, channels }
          : {}),
      },
    }
  }

  /** Any settings change: results are stale, estimate the selected file again. */
  function settingsChanged(): void {
    version += 1
    for (const item of items) {
      if (item.busy) continue
      item.result = null
      item.savedPath = null
      item.error = null
    }
    scheduleEstimate(ESTIMATE_DELAY_MS)
  }

  async function loadDefaults(): Promise<void> {
    try {
      options = await ipc.compressDefaults(strength)
      custom = []
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function setStrength(value: number): void {
    if (!Number.isFinite(value)) return
    strength = Math.max(0, Math.min(100, Math.round(value)))
    if (advanced) void loadDefaults()
    settingsChanged()
  }

  async function toggleAdvanced(on: boolean): Promise<void> {
    advanced = on
    if (on && !options) await loadDefaults()
    if (custom.length > 0) settingsChanged()
  }

  /** An advanced field changed: that format now overrides the slider. */
  function touch(format: Format): void {
    if (!custom.includes(format)) custom = [...custom, format]
    settingsChanged()
  }

  function scheduleEstimate(delay: number): void {
    clearTimeout(estimateTimer)
    estimateTimer = setTimeout(() => {
      const item = items[selected]
      // Video and audio are too slow for a live estimate.
      if (item && !isAv(item) && !item.result && !item.error && !busy) void run(item)
    }, delay)
  }

  function select(i: number): void {
    selected = i
    scheduleEstimate(0)
  }

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (busy) return
    await work(item)
  }

  /** One file, whatever else runs: the batch queue runs several at once. */
  async function work(item: Item): Promise<void> {
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('compress')
    const started = version
    item.jobId = jobId
    try {
      const result = await ipc.compressImage(jobId, item.info.path, params())
      if (cancelledJobIds.has(jobId)) item.error = { code: 'cancelled', message: 'cancelled' }
      else if (started === version) item.result = result
    } catch (e) {
      if (started === version || cancelledJobIds.has(jobId)) {
        item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
      }
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
    // Settings moved while this ran: the selected file needs a fresh estimate.
    if (started !== version) scheduleEstimate(0)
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
    const queue = new Batch('compress', cancelJobs)
    batch = queue
    await queue.run(
      items
        .filter((item) => !item.result)
        .map((item) => ({
          name: item.info.name,
          path: item.info.path,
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

  // ---- saving (same flow as Crop & Stretch) ---------------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && !item.busy && item.result === result
  }

  async function saveItem(item: Item, quiet = false, unattended = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'compress' as const,
      width: result.width,
      height: result.height,
      overwrite: false,
      unattended,
    }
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
    const ext = item.info.ext
    const dest = await save({ defaultPath: item.info.name, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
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
    if (e.key === 'Enter' && !e.ctrlKey && !e.altKey) {
      void runAll()
      e.preventDefault()
      return
    }
    const item = current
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

{#snippet optional(label: string, value: number | null, min: number, set: (v: number | null) => void)}
  <label>
    <span class="label">{label}</span>
    <input
      class="field"
      type="text"
      inputmode="decimal"
      use:numeric
      {min}
      placeholder={t('compress.av.auto')}
      disabled={busy}
      value={value ?? ''}
      onchange={(e) => {
        const raw = e.currentTarget.value.trim()
        const v = raw === '' ? null : evalNumber(raw)
        if (v === null) set(null)
        else if (Number.isFinite(v) && v >= min) set(v)
        else e.currentTarget.value = value === null ? '' : String(value)
        settingsChanged()
      }}
    />
  </label>
{/snippet}

{#snippet number(format: Format, label: string, value: number, min: number, max: number, step: number, apply: (v: number) => void)}
  <label>
    <span class="label">{label}</span>
    <input
      class="field"
      type="text" inputmode="decimal" use:numeric
      {min}
      {max}
      {step}
      disabled={busy}
      {value}
      onchange={(e) => {
        const v = evalNumber(e.currentTarget.value)
        if (!Number.isFinite(v)) return
        apply(Math.max(min, Math.min(max, v)))
        touch(format)
      }}
    />
  </label>
{/snippet}

{#snippet check(format: Format, label: string, value: boolean, apply: (v: boolean) => void)}
  <label class="check">
    <input
      type="checkbox"
      checked={value}
      disabled={busy}
      onchange={(e) => {
        apply(e.currentTarget.checked)
        touch(format)
      }}
    />
    {label}
  </label>
{/snippet}

<div class="tool">
  <!-- file list -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => select(i)}>
          {#if isAv(item)}
            <span class="thumb">{item.info.ext.toUpperCase()}</span>
          {:else}
            <img src={ipc.fileUrl(item.result?.path ?? item.info.path)} alt="" loading="lazy" decoding="async" />
          {/if}
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.result}
                {formatBytes(item.info.bytes)} → {formatBytes(item.result.bytes)}
                <span class="gain">{formatDelta(item.info.bytes, item.result.bytes)}</span>
              {:else if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else}
                <span class="muted">{formatBytes(item.info.bytes)}</span>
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

  <!-- preview -->
  <main class="preview well">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else if isAv(current)}
      {@const src = ipc.fileUrl(showAfter && current.result ? current.result.path : current.info.path)}
      <div class="player">
        {#if current.result}
          <div class="segments">
            <button class="btn" aria-pressed={!showAfter} onclick={() => (showAfter = false)}>{t('compare.before')}</button>
            <button class="btn" aria-pressed={showAfter} onclick={() => (showAfter = true)}>{t('compare.after')}</button>
          </div>
        {/if}
        {#if current.info.kind === 'video'}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video {src} controls></video>
        {:else}
          <audio {src} controls></audio>
        {/if}
      </div>
    {:else if current.info.width && current.info.height}
      <CompareCanvas
        before={current.info.path}
        after={current.result?.path ?? null}
        width={current.info.width}
        height={current.info.height}
      />
    {:else if current.result}
      <CompareSlider before={ipc.fileUrl(current.info.path)} after={ipc.fileUrl(current.result.path)} />
    {:else}
      <img class="single" src={ipc.fileUrl(current.info.path)} alt={current.info.name} />
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel plate rusted beam-l">
    {#if current}
      <label>
        <span class="label row-label">
          {t('compress.strength')}
          <span class="value">{advanced && custom.length > 0 ? t('compress.custom') : strength}</span>
        </span>
        <input
          type="range"
          min="0"
          max="100"
          step="1"
          value={strength}
          oninput={(e) => setStrength(e.currentTarget.valueAsNumber)}
        />
        <span class="scale small muted"><span>{t('compress.gentle')}</span><span>{t('compress.smallest')}</span></span>
      </label>

      <label class="check">
        <input type="checkbox" checked={advanced} onchange={(e) => toggleAdvanced(e.currentTarget.checked)} />
        {t('compress.advanced')}
      </label>

      {#if advanced && options}
        {@const o = options}
        {#if formats.includes('png')}
          <fieldset>
            <legend>PNG</legend>
            <div class="row">
              {@render number('png', t('compress.qualityMin'), o.png.qualityMin, 0, 100, 1, (v) => (o.png.qualityMin = v))}
              {@render number('png', t('compress.qualityMax'), o.png.qualityMax, 0, 100, 1, (v) => (o.png.qualityMax = v))}
              {@render number('png', t('compress.maxColors'), o.png.maxColors, 2, 256, 1, (v) => (o.png.maxColors = v))}
              {@render number('png', t('compress.dithering'), o.png.dithering, 0, 1, 0.1, (v) => (o.png.dithering = v))}
              {@render number('png', t('compress.speed'), o.png.speed, 1, 10, 1, (v) => (o.png.speed = v))}
              {@render number('png', t('compress.level'), o.png.level, 0, 6, 1, (v) => (o.png.level = v))}
            </div>
            {@render check('png', t('compress.losslessOnly'), o.png.losslessOnly, (v) => (o.png.losslessOnly = v))}
            {@render check('png', t('compress.zopfli'), o.png.zopfli, (v) => (o.png.zopfli = v))}
          </fieldset>
        {/if}
        {#if formats.includes('jpeg')}
          <fieldset>
            <legend>JPEG</legend>
            <div class="row">
              {@render number('jpeg', t('compress.quality'), o.jpeg.quality, 1, 100, 1, (v) => (o.jpeg.quality = v))}
              {@render number('jpeg', t('compress.smoothing'), o.jpeg.smoothing, 0, 100, 1, (v) => (o.jpeg.smoothing = v))}
            </div>
            <label>
              <span class="label">{t('compress.subsampling')}</span>
              <select
                class="field"
                value={o.jpeg.subsampling}
                disabled={busy}
                onchange={(e) => {
                  o.jpeg.subsampling = e.currentTarget.value as JpegSubsampling
                  touch('jpeg')
                }}
              >
                {#each SUBSAMPLING as s (s)}
                  <option value={s}>{t(`compress.subsampling.${s}`)}</option>
                {/each}
              </select>
            </label>
            {@render check('jpeg', t('compress.progressive'), o.jpeg.progressive, (v) => (o.jpeg.progressive = v))}
          </fieldset>
        {/if}
        {#if formats.includes('webp')}
          <fieldset>
            <legend>WebP</legend>
            <div class="row">
              {@render number('webp', t('compress.quality'), o.webp.quality, 0, 100, 1, (v) => (o.webp.quality = v))}
              {@render number('webp', t('compress.method'), o.webp.method, 0, 6, 1, (v) => (o.webp.method = v))}
            </div>
            <p class="muted small">{t('compress.webpKind')}</p>
          </fieldset>
        {/if}
        {#if formats.includes('gif')}
          <fieldset>
            <legend>GIF</legend>
            <div class="row">
              {@render number('gif', t('compress.colors'), o.gif.colors, 2, 256, 1, (v) => (o.gif.colors = v))}
              {@render number('gif', t('compress.quality'), o.gif.quality, 0, 100, 1, (v) => (o.gif.quality = v))}
              {@render number('gif', t('compress.dithering'), o.gif.dithering, 0, 1, 0.1, (v) => (o.gif.dithering = v))}
            </div>
          </fieldset>
        {/if}
      {/if}

      {#if hasAv}
        <fieldset>
          <legend>{t('compress.av.title')}</legend>
          {#if ffmpegReady === false}
            <p class="small">{t('compress.av.needsPack')}</p>
            <PackBundle id="video" onChange={() => void probeAll()} />
          {:else}
            {#if isAv(current) && current.media}
              <p class="small muted">{mediaLine(current.media)}</p>
            {/if}
            <label class="check">
              <input
                type="checkbox"
                checked={fitOn}
                disabled={busy}
                onchange={(e) => {
                  fitOn = e.currentTarget.checked
                  settingsChanged()
                }}
              />
              {t('compress.av.fit')}
            </label>
            {#if fitOn}
              <label>
                <span class="label">{t('compress.av.mb')}</span>
                <input
                  class="field"
                  type="text"
                  inputmode="decimal"
                  use:numeric
                  min="0.1"
                  step="1"
                  disabled={busy}
                  value={fitMb}
                  onchange={(e) => {
                    const v = evalNumber(e.currentTarget.value)
                    if (Number.isFinite(v) && v > 0) fitMb = Math.round(v * 100) / 100
                    e.currentTarget.value = String(fitMb)
                    settingsChanged()
                  }}
                />
              </label>
            {/if}
            <!-- On a Mac Compress always uses the CPU (D-121): nothing to choose. -->
            {#if !IS_MAC}
              <label class="check">
                <input
                  type="checkbox"
                  checked={cpuOnly}
                  disabled={busy}
                  onchange={(e) => {
                    cpuOnly = e.currentTarget.checked
                    settingsChanged()
                  }}
                />
                {t('compress.av.cpu')}
              </label>
            {/if}
            {#if advanced}
              {@const hasVideo = items.some((i) => i.info.kind === 'video')}
              {#if hasVideo}
                <label>
                  <span class="label">{t('compress.av.preset')}</span>
                  <select
                    class="field"
                    value={preset}
                    disabled={busy}
                    onchange={(e) => {
                      preset = e.currentTarget.value as EncoderPreset
                      settingsChanged()
                    }}
                  >
                    {#each PRESETS as p (p)}
                      <option value={p}>{t(`compress.av.preset.${p}`)}</option>
                    {/each}
                  </select>
                </label>
                <div class="row">
                  {@render optional(t('compress.av.maxKbps'), maxKbps, 100, (v) => (maxKbps = v === null ? null : Math.round(v)))}
                  {@render optional(t('compress.av.fps'), fpsLimit, 1, (v) => (fpsLimit = v))}
                </div>
              {/if}
              <label>
                <span class="label">{t('compress.av.audio')}</span>
                <select
                  class="field"
                  value={audioMode}
                  disabled={busy}
                  onchange={(e) => {
                    audioMode = e.currentTarget.value as AudioMode
                    settingsChanged()
                  }}
                >
                  {#each AUDIO_MODES as m (m)}
                    {#if m !== 'remove' || hasVideo}
                      <option value={m}>{t(`compress.av.audio.${m}`)}</option>
                    {/if}
                  {/each}
                </select>
              </label>
              {#if audioMode === 'encode'}
                {@render optional(t('compress.av.audioKbps'), audioKbps, 8, (v) => (audioKbps = v === null ? null : Math.round(v)))}
              {/if}
              {#if audioMode === 'auto' || audioMode === 'encode'}
                <div class="row">
                  <label>
                    <span class="label">{t('compress.av.sampleRate')}</span>
                    <select
                      class="field"
                      value={sampleRate === null ? '' : String(sampleRate)}
                      disabled={busy}
                      onchange={(e) => {
                        sampleRate = e.currentTarget.value ? Number(e.currentTarget.value) : null
                        settingsChanged()
                      }}
                    >
                      <option value="">{t('compress.av.keep')}</option>
                      {#each SAMPLE_RATES as r (r)}
                        <option value={String(r)}>{t('compress.av.hz', { khz: r / 1000 })}</option>
                      {/each}
                    </select>
                  </label>
                  <label>
                    <span class="label">{t('compress.av.channels')}</span>
                    <select
                      class="field"
                      value={channels === null ? '' : String(channels)}
                      disabled={busy}
                      onchange={(e) => {
                        channels = e.currentTarget.value ? Number(e.currentTarget.value) : null
                        settingsChanged()
                      }}
                    >
                      <option value="">{t('compress.av.keep')}</option>
                      <option value="2">{t('compress.av.stereo')}</option>
                      <option value="1">{t('compress.av.mono')}</option>
                    </select>
                  </label>
                </div>
              {/if}
            {/if}
          {/if}
        </fieldset>
      {/if}

      <button class="btn primary" title={t('compress.runAllTip')} disabled={busy} onclick={runAll}>
        {items.length > 1 ? t('compress.runAll') : t('compress.run')}
      </button>

      {#if items.length > 1 || batch}
        <BatchBar {batch} onClose={() => (batch = null)} />
      {/if}
      {#if activeJob && !batchRunning}
        <JobProgress fileName={activeJob.info.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}

      {#if totals.count > 1}
        <p class="small">
          {t('compress.total', { count: totals.count, before: formatBytes(totals.before), after: formatBytes(totals.after) })}
          <span class="gain">{formatDelta(totals.before, totals.after)}</span>
        </p>
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <span>
            {formatBytes(current.info.bytes)} → {formatBytes(current.result.bytes)}
            <span class="gain">{formatDelta(current.info.bytes, current.result.bytes)}</span>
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

  .pick img {
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    background: var(--well-0);
    box-shadow: var(--sunken);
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

  .gain {
    color: var(--hazard);
  }

  /* On the plate yellow would not read: stamp it dark instead. */
  .panel .gain {
    color: var(--ink-plate);
    font-weight: 700;
  }


  .x {
    height: 26px;
    padding: 0 8px;
  }

  .preview {
    display: grid;
    place-items: center;
    min-width: 0;
    min-height: 0;
    /* Checkerboard so transparency is visible, on the well's own colour. */
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%);
    background-size: 16px 16px;
    background-position: 0 0, 8px 8px;
  }

  .thumb {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    background: var(--well-0);
    box-shadow: var(--sunken);
    font-size: var(--fs-xs);
  }

  .player {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    padding: 16px;
  }

  .player video {
    flex: 1;
    min-height: 0;
    max-width: 100%;
  }

  .player audio {
    width: min(480px, 100%);
    margin: auto 0;
  }

  .segments {
    display: flex;
    gap: 2px;
  }

  /* The chosen key stays down with a lit strip along its bottom. */
  .btn[aria-pressed='true'] {
    box-shadow: var(--pressed), inset 0 -3px 0 var(--hazard);
  }

  .single {
    box-sizing: border-box;
    padding: 16px;
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .empty {
    max-width: 280px;
    text-align: center;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    /* clear of the rust that creeps in from the plate\'s edge */
    padding: 24px 20px 20px;
  }

  /* A long panel scrolls; its rows must not shrink to fit instead. */
  .panel > :global(*) {
    flex-shrink: 0;
  }

  .panel label {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .panel label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
  }

  .row-label {
    display: flex;
    justify-content: space-between;
  }

  .value {
    font-variant-numeric: tabular-nums;
  }

  .scale {
    display: flex;
    justify-content: space-between;
  }

  fieldset {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    /* A label on two lines does not push its field out of line with its neighbour. */
    align-items: end;
    gap: 8px;
  }

  .row .field {
    width: 100%;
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
