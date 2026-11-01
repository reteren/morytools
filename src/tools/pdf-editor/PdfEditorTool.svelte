<!--
  PDF Editor (docs/tools/pdf-editor.md): iLovePDF's tools, offline, through
  the MuPDF pack (PDF/A: Ghostscript; OCR: the ocr-<lang> packs).

    PDF list (left) · page thumbnails or one page (center) · action and its options (right)

  Files dropped or pasted (Ctrl+V lands under the mouse) over the pages go
  into the open document there; over the list, or opened with Ctrl+O, they
  are new documents. A document dragged onto another in the list is added to
  its end.

  Every action writes a new version of the document; Ctrl+Z steps back
  through them. Page edits in the grid (order, turns, deletions, inserted
  pages) are a plan first and become a version on Apply (or before any other
  action). Split and Protect give a file next to the document instead.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, open, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import PackCard from '../../lib/components/PackCard.svelte'
  import { formatBytes } from '../../lib/format'
  import { History } from '../../lib/history'
  import { errorText, systemLocales, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type {
    FileInfo,
    MoryError,
    OcrLanguage,
    PdfArea,
    PdfComparison,
    PdfChange,
    PdfFont,
    PdfMark,
    PdfNumberParams,
    PdfOp,
    PdfPage,
    PdfSplitMode,
    PdfWatermarkParams,
  } from '../../lib/types'
  import CompareView from './CompareView.svelte'
  import PageGrid from './PageGrid.svelte'
  import PageView from './PageView.svelte'
  import PositionPicker from './PositionPicker.svelte'
  import SignaturePad from './SignaturePad.svelte'
  import {
    entrySize,
    hexToRgb,
    identityPlan,
    newKey,
    placeStrokes,
    planIsIdentity,
    PICTURE_EXTENSIONS,
    rgbToHex,
    type PageTool,
    type PlanEntry,
  } from './pdf'

  type Action =
    | 'organize'
    | 'merge'
    | 'split'
    | 'repair'
    | 'pdfA'
    | 'ocr'
    | 'pageNumbers'
    | 'watermark'
    | 'crop'
    | 'edit'
    | 'sign'
    | 'redact'
    | 'protect'
    | 'unlock'
    | 'compare'

  const GROUPS: { id: string; actions: Action[] }[] = [
    { id: 'pages', actions: ['organize', 'merge', 'split'] },
    { id: 'edit', actions: ['pageNumbers', 'watermark', 'crop', 'edit', 'sign', 'redact'] },
    { id: 'optimize', actions: ['repair', 'pdfA', 'ocr'] },
    { id: 'security', actions: ['protect', 'unlock', 'compare'] },
  ]
  /** Only where they make sense: Repair for a damaged file, OCR without text… */
  function offered(a: Action, d: Doc | undefined): boolean {
    if (!d) return true
    switch (a) {
      case 'merge':
      case 'compare':
        return docs.length > 1
      case 'repair':
        return d.repaired || (!!d.error && d.error.code !== 'packMissing')
      case 'unlock':
        return d.encrypted
      case 'ocr':
        return !d.hasText
      // Archiving a PDF made of pictures here is not what it is for.
      case 'pdfA':
        return !d.fromPictures
      default:
        return true
    }
  }

  /** Actions that work on one page, large. */
  const PAGE_ACTIONS: Action[] = ['crop', 'edit', 'sign', 'redact']
  const THUMB_DPI = 36
  const COMPARE_DPI = 72
  const PAGE_DPI = 120

  interface Version {
    path: string
    pages: PdfPage[]
  }

  /** What undo restores. */
  interface Snapshot {
    at: number
    plan: PlanEntry[]
    marks: PdfMark[]
    areas: PdfArea[]
  }

  interface Doc {
    id: number
    name: string
    /** The file it came from: names the saved copy. */
    source: string
    /** Locked with a password nobody gave yet. */
    locked: boolean
    /** No page info yet (the MuPDF pack is missing). */
    unknown: boolean
    /** Made here (Merge): its first version is a result to save. */
    made: boolean
    /** Made of pictures dropped here. */
    fromPictures: boolean
    /** Opened only after MuPDF rebuilt its structure. */
    repaired: boolean
    /** A password or restrictions. */
    encrypted: boolean
    /** Has text (not a scan or pictures). */
    hasText: boolean
    versions: Version[]
    at: number
    plan: PlanEntry[]
    marks: PdfMark[]
    areas: PdfArea[]
    /** Split's zip or a protected copy: a file beside the document. */
    exported: { path: string; bytes: number; parts: number; kind: 'split' | 'protect' } | null
    savedPath: string | null
    exportSavedPath: string | null
    error: MoryError | null
    busy: boolean
    progress: number
    jobId: string | null
    cancelling: boolean
  }

  let docs = $state<Doc[]>([])
  let selected = $state(0)
  let action = $state<Action>('organize')
  let installed = $state<Set<string> | null>(null)
  /** Page pictures per dpi and file: `${dpi}|${path}`. */
  let thumbs = $state<Record<string, string[]>>({})
  /** Page sizes of every file a plan can point at. */
  let pagesByPath = $state<Record<string, PdfPage[]>>({})
  let pageImages = $state<Record<string, string>>({})
  let selectedPages = $state<Set<string>>(new Set())
  let menu = $state<{ index: number; x: number; y: number } | null>(null)
  let docId = 0
  let pageGrid = $state<PageGrid>()
  let centerEl = $state<HTMLElement>()
  const histories = new Map<number, History>()
  const cancelled = new Set<string>()

  // Page view (Crop, Edit, Sign, Redact).
  let pageIndex = $state(0)
  let pageTool = $state<PageTool>('select')
  let selectedMark = $state<number | null>(null)
  let crop = $state<[number, number, number, number] | null>(null)
  let cropScope = $state<'page' | 'all' | 'selected'>('all')
  let style = $state({ color: [20, 20, 20] as [number, number, number], size: 16, lineWidth: 2, fill: false, fillColor: [255, 230, 120] as [number, number, number], opacity: 1, font: 'sans' as PdfFont })

  // Sign.
  let signKind = $state<'draw' | 'type' | 'image'>('draw')
  let signStrokes = $state<[number, number][][]>([])
  let signName = $state('')
  let signImage = $state<{ path: string; aspect: number } | null>(null)
  let signColor = $state<[number, number, number]>([20, 40, 140])
  let placing = $state<'signature' | 'date' | 'initials' | null>(null)
  let initials = $state('')

  // Options of the other actions.
  let splitMode = $state<PdfSplitMode>('ranges')
  let splitRanges = $state('1-2')
  let splitEvery = $state(1)
  let languages = $state<OcrLanguage[]>([])
  let chosenLanguages = $state<string[]>(['eng'])
  let numbers = $state<PdfNumberParams>({ position: 'bottom', margin: 28, template: '{n}', size: 11, color: [0, 0, 0], font: 'sans', start: 1, range: { from: 1, to: null } })
  let watermark = $state<PdfWatermarkParams>({ text: 'CONFIDENTIAL', image: null, size: 60, scale: 0.4, color: [200, 30, 30], font: 'sans', opacity: 0.3, rotation: 45, position: 'center', tile: false, range: { from: 1, to: null } })
  let watermarkKind = $state<'text' | 'image'>('text')
  let protect = $state({ userPassword: '', ownerPassword: '', allowPrint: true, allowCopy: false, allowEdit: false })
  let unlockPassword = $state('')
  let compareWith = $state<number | null>(null)
  let comparison = $state<{ a: number; b: number; result: PdfComparison } | null>(null)
  let compareFocus = $state<{ side: 'a' | 'b'; change: PdfChange } | null>(null)

  const doc = $derived(docs[selected])
  const version = $derived(doc ? doc.versions[doc.at] : undefined)
  const busy = $derived(docs.some((d) => d.busy))
  const activeJob = $derived(docs.find((d) => d.busy))
  const hasMupdf = $derived(installed?.has('mupdf') ?? true)
  const pageMode = $derived(PAGE_ACTIONS.includes(action))
  const shownGroups = $derived(GROUPS.map((g) => ({ ...g, actions: g.actions.filter((a) => offered(a, doc)) })).filter((g) => g.actions.length > 0))
  // An action that is no longer offered (another file chosen, the damage repaired…) falls back to Organize.
  $effect(() => {
    if (!busy && !offered(action, doc)) setAction('organize')
  })
  const planDirty = $derived(!!doc && !!version && !planIsIdentity(doc.plan, version.path, version.pages.length))
  const modified = $derived(!!doc && (doc.at > 0 || doc.made || planDirty))
  const pending = $derived(!!doc && (doc.marks.length > 0 || doc.areas.length > 0))
  const pageCount = $derived(version?.pages.length ?? 0)
  const viewPage = $derived(version?.pages[Math.min(pageIndex, Math.max(0, pageCount - 1))])
  const viewImage = $derived(version ? pageImages[`${version.path}#${pageIndex}`] : undefined)
  const selectedIndices = $derived(doc ? doc.plan.flatMap((e, i) => (selectedPages.has(e.key) ? [i] : [])) : [])
  const mark = $derived(doc && selectedMark !== null ? doc.marks[selectedMark] : undefined)

  // ---- intake -------------------------------------------------------------------

  /** Files at this point go into the open document (over the pages), not into new ones. */
  function intoOpen(at: { x: number; y: number } | undefined): boolean {
    const r = centerEl?.getBoundingClientRect()
    if (!at || !r || !doc || doc.locked || doc.unknown || !hasMupdf) return false
    return at.x >= r.left && at.x <= r.right && at.y >= r.top && at.y <= r.bottom
  }

  /** What a drop where the files are now would do: shown before it happens. */
  const dropZone = $derived(app.dragAt ? (intoOpen(app.dragAt) ? 'open' : 'new') : null)
  const fileDropAt = $derived(dropZone === 'open' && !pageMode && pageGrid && app.dragAt ? pageGrid.dropIndex(app.dragAt.x, app.dragAt.y) : null)

  async function add(files: FileInfo[], at?: { x: number; y: number }): Promise<void> {
    if (at && intoOpen(at)) {
      const usable = files.filter((f) => f.ext === 'pdf' || f.kind === 'image' || f.kind === 'animated')
      for (const f of files) if (!usable.includes(f)) toast(t('files.unsupported', { name: f.name, ext: f.ext }))
      const index = !pageMode && pageGrid ? pageGrid.dropIndex(at.x, at.y) : undefined
      if (usable.length > 0) await insertPaths(usable.map((f) => f.path), index)
      return
    }
    const pictures = files.filter((f) => f.kind === 'image' || f.kind === 'animated')
    for (const info of files) {
      if (pictures.includes(info)) continue
      if (info.ext !== 'pdf') {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      const d: Doc = {
        id: ++docId,
        name: info.name,
        source: info.path,
        locked: false,
        unknown: true,
        made: false,
        fromPictures: false,
        repaired: false,
        encrypted: false,
        hasText: true,
        versions: [{ path: info.path, pages: [] }],
        at: 0,
        plan: [],
        marks: [],
        areas: [],
        exported: null,
        savedPath: null,
        exportSavedPath: null,
        error: null,
        busy: false,
        progress: 0,
        jobId: null,
        cancelling: false,
      }
      histories.set(d.id, new History())
      docs.push(d)
      await loadInfo(docs[docs.length - 1]!)
    }
    if (docs.length > 0 && selected >= docs.length) selected = docs.length - 1
    if (pictures.length > 0) await fromPictures(pictures)
  }

  /** Pictures dropped together become one new PDF, a page each, in their order. */
  async function fromPictures(pictures: FileInfo[]): Promise<void> {
    const first = pictures[0]!
    const d: Doc = {
      id: ++docId,
      name: first.name.replace(/\.[^.]+$/, '.pdf'),
      source: first.path,
      locked: false,
      unknown: false,
      made: true,
      fromPictures: true,
      repaired: false,
      encrypted: false,
      hasText: false,
      versions: [{ path: first.path, pages: [] }],
      at: 0,
      plan: [],
      marks: [],
      areas: [],
      exported: null,
      savedPath: null,
      exportSavedPath: null,
      error: null,
      busy: false,
      progress: 0,
      jobId: null,
      cancelling: false,
    }
    histories.set(d.id, new History())
    docs.push(d)
    const added = docs[docs.length - 1]!
    selected = docs.length - 1
    const pages = pictures.map((f) => ({ kind: 'image' as const, path: f.path }))
    if (await runOp(added, { op: 'assemble', pages }, 'version')) {
      // The new PDF is the document's start: no undo back to the picture.
      added.versions.splice(0, added.at)
      added.at = 0
      histories.get(added.id)?.clear()
    }
  }

  async function loadInfo(d: Doc): Promise<void> {
    try {
      const info = await ipc.pdfInfo(d.versions[0]!.path)
      d.unknown = false
      d.locked = info.needsPassword
      d.repaired = info.repaired ?? false
      d.encrypted = info.encrypted ?? false
      d.hasText = info.hasText ?? true
      if (!info.needsPassword) setPages(d, 0, info.pages)
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code === 'packMissing') void loadPacks()
      else d.error = err
    }
  }

  function setPages(d: Doc, at: number, pages: PdfPage[]): void {
    const v = d.versions[at]!
    v.pages = pages
    pagesByPath[v.path] = pages
    if (at === d.at) d.plan = identityPlan(v.path, pages)
    void ensureThumbs(v.path)
  }

  async function ensureThumbs(path: string, dpi = THUMB_DPI): Promise<void> {
    const key = `${dpi}|${path}`
    if (thumbs[key]) return
    thumbs[key] = []
    try {
      thumbs[key] = await ipc.pdfRender(ipc.newJobId('pdf-editor'), path, dpi)
    } catch (e) {
      delete thumbs[key]
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function ensurePageImage(path: string, page: number): Promise<void> {
    const key = `${path}#${page}`
    if (pageImages[key] !== undefined) return
    pageImages[key] = ''
    try {
      const [img] = await ipc.pdfRender(ipc.newJobId('pdf-editor'), path, PAGE_DPI, page)
      if (img) pageImages[key] = img
    } catch (e) {
      delete pageImages[key]
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  $effect(() => {
    if (pageMode && version && pageCount > 0) void ensurePageImage(version.path, Math.min(pageIndex, pageCount - 1))
  })

  async function loadPacks(): Promise<void> {
    try {
      installed = new Set((await ipc.listPacks()).filter((p) => p.installed).map((p) => p.id))
      languages = await ipc.pdfLanguages()
      const have = languages.filter((l) => l.installed).map((l) => l.code)
      chosenLanguages = chosenLanguages.filter((c) => have.includes(c))
      if (chosenLanguages.length === 0 && have[0]) chosenLanguages = [have[0]]
    } catch {
      installed = null
    }
  }

  async function packsChanged(): Promise<void> {
    await loadPacks()
    for (const d of docs) if (d.unknown) await loadInfo(d)
  }

  onMount(() => {
    app.ownDropVeil = true
    void loadPacks().then(() => add(takePending()))
    const offFiles = onFiles((files, at) => void add(files, at))
    const progress = ipc.onJobProgress((p) => {
      const d = docs.find((x) => x.jobId === p.jobId)
      if (d) d.progress = p.fraction
    })
    return () => {
      app.ownDropVeil = false
      cancelJobs()
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- history -------------------------------------------------------------------

  function snap(d: Doc): Snapshot {
    return $state.snapshot({ at: d.at, plan: d.plan, marks: d.marks, areas: d.areas }) as Snapshot
  }

  function restore(d: Doc, s: Snapshot): void {
    const copy = structuredClone(s)
    d.at = copy.at
    d.plan = copy.plan
    d.marks = copy.marks
    d.areas = copy.areas
    selectedMark = null
    const v = d.versions[d.at]
    if (v) void ensureThumbs(v.path)
  }

  /** Runs `change` on `d` as one undo step. */
  function commit(d: Doc, change: () => void): void {
    const before = snap(d)
    change()
    const after = snap(d)
    histories.get(d.id)?.execute({ do: () => restore(d, after), undo: () => restore(d, before) })
  }

  // ---- running -------------------------------------------------------------------

  /** Runs `op` for `d`: a new version, or a file beside it (`exported`). */
  async function runOp(d: Doc, op: PdfOp, as: 'version' | 'split' | 'protect'): Promise<boolean> {
    if (busy) return false
    d.busy = true
    d.cancelling = false
    d.error = null
    d.progress = 0
    const jobId = ipc.newJobId('pdf-editor')
    d.jobId = jobId
    try {
      const res = await ipc.pdfEdit(jobId, $state.snapshot(op) as PdfOp)
      if (cancelled.has(jobId)) throw { code: 'cancelled', message: 'cancelled' }
      if (as === 'version') {
        commit(d, () => {
          d.versions.splice(d.at + 1)
          d.versions.push({ path: res.path, pages: res.pages })
          d.at = d.versions.length - 1
          d.plan = identityPlan(res.path, res.pages)
          d.marks = []
          d.areas = []
        })
        pagesByPath[res.path] = res.pages
        d.savedPath = null
        // A split or protected copy was of the version before.
        d.exported = null
        void ensureThumbs(res.path)
      } else {
        d.exported = { path: res.path, bytes: res.bytes, parts: res.parts, kind: as }
        d.exportSavedPath = null
      }
      return true
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code === 'packMissing') void loadPacks()
      d.error = cancelled.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : err
      return false
    } finally {
      cancelled.delete(jobId)
      d.busy = false
      d.cancelling = false
      d.jobId = null
    }
  }

  /** Grid edits become a version before anything else runs on the pages. */
  async function applyPlan(d: Doc): Promise<boolean> {
    const v = d.versions[d.at]!
    if (planIsIdentity(d.plan, v.path, v.pages.length)) return true
    if (d.plan.length === 0) {
      d.error = { code: 'invalidParams', message: t('pdf.noPages') }
      return false
    }
    return runOp(d, { op: 'assemble', pages: d.plan.map((e) => e.source) }, 'version')
  }

  /** Applies the grid plan, then builds the op from the version it left. */
  async function run(build: (input: string, d: Doc) => PdfOp | null, as: 'version' | 'split' | 'protect' = 'version'): Promise<boolean> {
    const d = doc
    if (!d || busy || d.locked) return false
    if (!(await applyPlan(d))) return false
    const op = build(d.versions[d.at]!.path, d)
    return op ? await runOp(d, op, as) : false
  }

  /** Repaired: the button goes away, its job is done. */
  async function repair(): Promise<void> {
    const d = doc
    if (d && (await run((input) => ({ op: 'repair', input })))) {
      d.repaired = false
      d.error = null
    }
  }

  function cancelJobs(): void {
    for (const d of docs) {
      if (!d.busy || !d.jobId || d.cancelling) continue
      d.cancelling = true
      cancelled.add(d.jobId)
      ipc.cancelJob(d.jobId).catch((e) => toast(errorText(ipc.asMoryError(e))))
    }
  }

  // ---- Organize: the plan ----------------------------------------------------------

  const pagesOf = (path: string) => pagesByPath[path]
  function thumbOf(e: PlanEntry): string | null {
    if (e.source.kind !== 'page') return null
    return thumbs[`${THUMB_DPI}|${e.source.path}`]?.[e.source.index] ?? null
  }

  function targets(): string[] {
    if (!doc) return []
    return selectedPages.size > 0 ? doc.plan.filter((e) => selectedPages.has(e.key)).map((e) => e.key) : []
  }

  function rotate(deg: number, keys = targets()): void {
    const d = doc
    if (!d || keys.length === 0) return
    commit(d, () => {
      for (const e of d.plan) if (keys.includes(e.key) && e.source.kind === 'page') e.source.rotate = (e.source.rotate + deg + 360) % 360
    })
  }

  function removePages(keys = targets()): void {
    const d = doc
    if (!d || keys.length === 0) return
    commit(d, () => {
      d.plan = d.plan.filter((e) => !keys.includes(e.key))
    })
    selectedPages = new Set()
  }

  function extractPages(keys = targets()): void {
    const d = doc
    if (!d || keys.length === 0) return
    commit(d, () => {
      d.plan = d.plan.filter((e) => keys.includes(e.key))
    })
  }

  function movePages(keys: string[], index: number): void {
    const d = doc
    if (!d) return
    commit(d, () => {
      const moving = d.plan.filter((e) => keys.includes(e.key))
      const rest = d.plan.filter((e) => !keys.includes(e.key))
      rest.splice(index, 0, ...moving)
      d.plan = rest
    })
  }

  /** After the last selected page, or at the end. */
  function insertAt(): number {
    return selectedIndices.length > 0 ? selectedIndices[selectedIndices.length - 1]! + 1 : (doc?.plan.length ?? 0)
  }

  function insertBlank(at = insertAt()): void {
    const d = doc
    if (!d) return
    const near = d.plan[Math.max(0, at - 1)]
    const size = near ? entrySize(near, pagesOf) : { width: 595, height: 842 }
    commit(d, () => {
      d.plan.splice(at, 0, { key: newKey(), source: { kind: 'blank', width: size.width, height: size.height } })
    })
  }

  async function insertPdf(at?: number): Promise<void> {
    if (!doc || busy) return
    const chosen = await open({ multiple: true, filters: [{ name: t('pdf.pdfOrPictures'), extensions: ['pdf', ...PICTURE_EXTENSIONS] }] })
    if (Array.isArray(chosen) && chosen.length > 0) await insertPaths(chosen, at)
  }

  /** PDFs and pictures into the open document's plan, at `at` or after the selection. */
  async function insertPaths(chosen: string[], at = insertAt()): Promise<void> {
    const d = doc
    if (!d || busy) return
    const ext = (p: string) => p.split('.').pop()?.toLowerCase() ?? ''
    const pdfs = chosen.filter((p) => ext(p) === 'pdf')
    const pictures = chosen.filter((p) => ext(p) !== 'pdf')
    try {
      // Pictures go in as a PDF made of them, after the chosen PDFs.
      if (pictures.length > 0) {
        const made = await ipc.pdfEdit(ipc.newJobId('pdf-editor'), { op: 'assemble', pages: pictures.map((path) => ({ kind: 'image' as const, path })) })
        pdfs.push(made.path)
      }
      const entries: PlanEntry[] = []
      for (const p of pdfs) {
        const info = await ipc.pdfInfo(p)
        if (info.needsPassword) {
          toast(t('error.wrongPassword'))
          continue
        }
        pagesByPath[p] = info.pages
        void ensureThumbs(p)
        entries.push(...info.pages.map((_, index) => ({ key: newKey(), source: { kind: 'page' as const, path: p, index, rotate: 0 } })))
      }
      if (entries.length === 0) return
      commit(d, () => {
        d.plan.splice(Math.min(at, d.plan.length), 0, ...entries)
      })
      // The page view shows a version: the new pages must become part of it.
      if (pageMode) await applyPlan(d)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function selectAll(): void {
    if (doc) selectedPages = new Set(doc.plan.map((e) => e.key))
  }

  function openPage(i: number): void {
    if (planDirty) {
      void (async () => {
        if (doc && (await applyPlan(doc))) {
          pageIndex = i
          action = 'edit'
        }
      })()
      return
    }
    pageIndex = i
    if (!pageMode) action = 'edit'
  }

  function menuAction(kind: 'left' | 'right' | 'delete' | 'extract' | 'blank' | 'open'): void {
    if (!menu || !doc) return
    const i = menu.index
    const keys = targets().length > 0 ? targets() : [doc.plan[i]!.key]
    menu = null
    if (kind === 'left') rotate(-90, keys)
    else if (kind === 'right') rotate(90, keys)
    else if (kind === 'delete') removePages(keys)
    else if (kind === 'extract') extractPages(keys)
    else if (kind === 'blank') insertBlank(i + 1)
    else openPage(i)
  }

  /** A locked file opened with its password: the unlocked copy is where it starts. */
  async function unlockLocked(d: Doc): Promise<void> {
    if (!unlockPassword || busy) return
    if (!(await runOp(d, { op: 'unlock', input: d.versions[0]!.path, password: unlockPassword }, 'version'))) return
    d.versions.splice(0, d.at)
    d.at = 0
    d.locked = false
    d.made = true
    histories.get(d.id)?.clear()
    unlockPassword = ''
  }

  // ---- Merge, Split, Compare ----------------------------------------------------

  async function merge(): Promise<void> {
    if (busy || docs.length < 2 || docs.some((d) => d.locked || d.unknown)) return
    const pages = docs.flatMap((d) => d.plan.map((e) => $state.snapshot(e.source)))
    const first = docs[0]!
    const d: Doc = {
      ...structuredClone($state.snapshot(first)),
      id: ++docId,
      name: t('pdf.merge.fileName'),
      made: true,
      fromPictures: docs.every((d) => d.fromPictures),
      repaired: false,
      encrypted: false,
      hasText: docs.some((d) => d.hasText),
      versions: [{ path: first.versions[first.at]!.path, pages: [] }],
      at: 0,
      plan: [],
      marks: [],
      areas: [],
      exported: null,
      savedPath: null,
      exportSavedPath: null,
      error: null,
    }
    histories.set(d.id, new History())
    docs.push(d)
    const added = docs[docs.length - 1]!
    selected = docs.length - 1
    if (await runOp(added, { op: 'assemble', pages }, 'version')) {
      // The merged file is the document's start: no undo back to the first file.
      added.versions.splice(0, added.at)
      added.at = 0
      histories.get(added.id)?.clear()
      action = 'organize'
    } else {
      docs.pop()
      selected = Math.max(0, docs.length - 1)
    }
  }

  async function compare(): Promise<void> {
    const a = doc
    const b = docs.find((d) => d.id === compareWith)
    if (!a || !b || busy || a.locked || b.locked) return
    if (!(await applyPlan(a)) || !(await applyPlan(b))) return
    const pa = a.versions[a.at]!.path
    const pb = b.versions[b.at]!.path
    a.busy = true
    const jobId = ipc.newJobId('pdf-editor')
    a.jobId = jobId
    a.error = null
    try {
      const result = await ipc.pdfCompare(jobId, pa, pb)
      comparison = { a: a.id, b: b.id, result }
      compareFocus = null
      void ensureThumbs(pa, COMPARE_DPI)
      void ensureThumbs(pb, COMPARE_DPI)
    } catch (e) {
      a.error = ipc.asMoryError(e)
    } finally {
      a.busy = false
      a.jobId = null
    }
  }

  const compareDocs = $derived(comparison ? { a: docs.find((d) => d.id === comparison!.a), b: docs.find((d) => d.id === comparison!.b) } : null)

  // ---- page view: marks, areas, crop ----------------------------------------------

  function newMark(kind: 'text' | 'rect' | 'ellipse' | 'line' | 'ink', a: [number, number], b: [number, number]): PdfMark {
    const base = { page: pageIndex, opacity: style.opacity }
    const color = $state.snapshot(style.color) as [number, number, number]
    switch (kind) {
      case 'text':
        return { ...base, kind, x: a[0], y: a[1], size: style.size, text: t('pdf.edit.newText'), font: style.font, anchor: 'left', color, rotation: 0 }
      case 'line':
        return { ...base, kind, x1: a[0], y1: a[1], x2: b[0], y2: b[1], color, lineWidth: style.lineWidth }
      case 'ink':
        return { ...base, kind, strokes: [[a]], color, lineWidth: style.lineWidth }
      default:
        return {
          ...base,
          kind,
          x: Math.min(a[0], b[0]),
          y: Math.min(a[1], b[1]),
          width: Math.abs(b[0] - a[0]),
          height: Math.abs(b[1] - a[1]),
          stroke: color,
          fill: style.fill ? ($state.snapshot(style.fillColor) as [number, number, number]) : null,
          lineWidth: style.lineWidth,
          rotation: 0,
        }
    }
  }

  function addMark(m: PdfMark): void {
    const d = doc
    if (!d) return
    commit(d, () => d.marks.push(m))
    selectedMark = d.marks.length - 1
    if (m.kind === 'text') {
      pageTool = 'select'
      // After the click's mousedown, which focuses the canvas.
      setTimeout(() => {
        const field = document.querySelector<HTMLTextAreaElement>('#pdf-mark-text')
        field?.focus()
        field?.select()
      }, 0)
    }
    if (placing === 'date' || placing === 'initials') placing = null
  }

  function changeMark(i: number, m: PdfMark): void {
    const d = doc
    if (!d) return
    commit(d, () => (d.marks[i] = m))
  }

  function editMark(patch: Partial<PdfMark>): void {
    const d = doc
    if (!d || selectedMark === null || !d.marks[selectedMark]) return
    const i = selectedMark
    changeMark(i, { ...$state.snapshot(d.marks[i]!), ...patch } as PdfMark)
  }

  function deleteMark(): void {
    const d = doc
    if (!d || selectedMark === null) return
    const i = selectedMark
    commit(d, () => d.marks.splice(i, 1))
    selectedMark = null
  }

  function addArea(a: PdfArea): void {
    const d = doc
    if (d) commit(d, () => d.areas.push(a))
  }

  function removeArea(i: number): void {
    const d = doc
    if (d) commit(d, () => d.areas.splice(i, 1))
  }

  function today(): string {
    // WebView2 always reports en-US; the system languages come from Rust.
    return new Date().toLocaleDateString(systemLocales())
  }

  /** What a click on the page places in Sign. */
  function placeOnPage(x: number, y: number): PdfMark | null {
    const color = $state.snapshot(signColor) as [number, number, number]
    if (placing === 'date' || placing === 'initials') {
      const text = placing === 'date' ? today() : initials.trim()
      if (!text) return null
      return { kind: 'text', page: pageIndex, x, y, size: 14, text, font: 'sans', anchor: 'center', color, opacity: 1, rotation: 0 }
    }
    const w = 170
    if (signKind === 'draw') {
      if (signStrokes.length === 0) return null
      const h = (w * 110) / 260
      return { kind: 'ink', page: pageIndex, strokes: placeStrokes($state.snapshot(signStrokes) as [number, number][][], x - w / 2, y - h / 2, w, h), color, lineWidth: 2, opacity: 1 }
    }
    if (signKind === 'type') {
      if (!signName.trim()) return null
      return { kind: 'text', page: pageIndex, x, y, size: 30, text: signName.trim(), font: 'script', anchor: 'center', color, opacity: 1, rotation: 0 }
    }
    if (!signImage) return null
    const h = w * signImage.aspect
    return { kind: 'image', page: pageIndex, x: x - w / 2, y: y - h / 2, width: w, height: h, path: signImage.path, opacity: 1, rotation: 0 }
  }

  async function pickImage(): Promise<{ path: string; aspect: number } | null> {
    const picked = await open({ multiple: false, filters: [{ name: t('pdf.images'), extensions: PICTURE_EXTENSIONS }] })
    if (typeof picked !== 'string') return null
    const img = new Image()
    img.src = ipc.fileUrl(picked)
    try {
      await img.decode()
    } catch {
      toast(t('error.image'))
      return null
    }
    return { path: picked, aspect: img.naturalHeight / Math.max(1, img.naturalWidth) }
  }

  async function placeImage(): Promise<void> {
    const pic = await pickImage()
    if (!pic) return
    signImageForEdit = pic
    pageTool = 'place'
  }
  let signImageForEdit = $state<{ path: string; aspect: number } | null>(null)

  function placeForEdit(x: number, y: number): PdfMark | null {
    if (!signImageForEdit) return null
    const w = Math.min(200, (viewPage?.width ?? 400) / 2)
    const h = w * signImageForEdit.aspect
    const m: PdfMark = { kind: 'image', page: pageIndex, x: x - w / 2, y: y - h / 2, width: w, height: h, path: signImageForEdit.path, opacity: style.opacity, rotation: 0 }
    pageTool = 'select'
    return m
  }

  function goPage(n: number): void {
    pageIndex = Math.max(0, Math.min(pageCount - 1, n))
    selectedMark = null
  }

  function setAction(a: Action): void {
    action = a
    menu = null
    selectedMark = null
    placing = null
    if (a === 'edit') pageTool = 'select'
    if (a === 'redact') pageTool = 'redact'
    if (a === 'crop') pageTool = 'crop'
    if (a === 'sign') pageTool = 'place'
    if (PAGE_ACTIONS.includes(a) && selectedIndices.length > 0) pageIndex = selectedIndices[0]!
    // The page view shows the document's version: a blank or inserted page
    // in the grid must become part of it first, or it cannot be reached.
    if (PAGE_ACTIONS.includes(a) && doc && planDirty && !busy) void applyPlan(doc)
    if (a === 'compare' && compareWith === null) compareWith = docs.find((d) => d !== doc)?.id ?? null
  }

  function applyMarks(): void {
    void run((input, d) => (d.marks.length ? { op: 'stamp', input, marks: $state.snapshot(d.marks) as PdfMark[] } : null))
  }

  function applyRedaction(): void {
    void run((input, d) => (d.areas.length ? { op: 'redact', input, areas: $state.snapshot(d.areas) as PdfArea[] } : null))
  }

  function applyCrop(): void {
    if (!crop) return
    const rect = $state.snapshot(crop) as [number, number, number, number]
    const pages = cropScope === 'all' ? [] : cropScope === 'page' ? [pageIndex] : selectedIndices
    if (cropScope === 'selected' && pages.length === 0) {
      toast(t('pdf.crop.noneSelected'))
      return
    }
    void run((input) => ({ op: 'crop', input, pages, rect })).then(() => (crop = null))
  }

  // ---- saving (as in the other tools) ------------------------------------------------

  async function saveDoc(d: Doc, quiet = false): Promise<string | null> {
    if (d.busy || d.locked) return null
    if (d.marks.length > 0 || d.areas.length > 0) {
      toast(t('pdf.applyFirst'))
      return null
    }
    if (!(await applyPlan(d))) return null
    if (d.at === 0 && !d.made) {
      if (!quiet) toast(t('pdf.nothingToSave'))
      return null
    }
    return saveFile(d.versions[d.at]!.path, d, (p) => (d.savedPath = p), quiet)
  }

  async function saveFile(staged: string, d: Doc, done: (path: string) => void, quiet = false): Promise<string | null> {
    const args = { staged, source: d.source, tool: 'pdf-editor' as const, width: null, height: null, overwrite: false }
    try {
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await ask(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      done(outcome.path)
      if (!quiet) toast(t('result.saved', { path: outcome.path }))
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveAsFile(staged: string, d: Doc, done: (path: string) => void): Promise<void> {
    const ext = staged.split('.').pop() ?? 'pdf'
    const dest = await save({ defaultPath: d.name.replace(/\.[^.]+$/, `.${ext}`), filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!dest) return
    try {
      const path = await ipc.saveResultTo(staged, dest)
      done(path)
      toast(t('result.saved', { path }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveDocAs(d: Doc): Promise<void> {
    if (d.busy || d.locked || pending) return
    if (!(await applyPlan(d))) return
    await saveAsFile(d.versions[d.at]!.path, d, (p) => (d.savedPath = p))
  }

  async function saveAll(): Promise<void> {
    if (busy) return
    let last: string | null = null
    for (const d of docs) if (d.at > 0 || d.made || !planIsIdentity(d.plan, d.versions[d.at]!.path, d.versions[d.at]!.pages.length)) last = (await saveDoc(d, true)) ?? last
    if (last) {
      toast(t('result.saved', { path: last }))
      if (app.settings?.output.openFolderAfterSaveAll) void showInFolder(last)
    }
  }

  async function copyDoc(d: Doc): Promise<void> {
    if (d.busy || d.locked || pending) return
    if (!(await applyPlan(d))) return
    try {
      await ipc.copyImageToClipboard(d.versions[d.at]!.path)
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function showInFolder(path: string): Promise<void> {
    try {
      await revealItemInDir(path)
    } catch {
      toast(t('error.revealFile'))
    }
  }

  // ---- keys ----------------------------------------------------------------------

  function onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || isEditable(e.target)) return
    const act = actionFor(e)
    if (act === 'back') {
      if (menu) menu = null
      else if (busy) cancelJobs()
      else if (placing) placing = null
      else return
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const d = doc
    if (!d) return
    if (e.key === 'Delete' || e.key === 'Backspace') {
      if (pageMode && selectedMark !== null) deleteMark()
      else if (!pageMode && action !== 'compare') removePages()
      else return
      e.preventDefault()
      return
    }
    if ((e.ctrlKey || e.metaKey) && e.code === 'KeyA') {
      // Never the browser's select-all over the interface.
      if (!pageMode) selectAll()
      e.preventDefault()
      return
    }
    if (pageMode && (e.key === 'PageDown' || e.key === 'PageUp')) {
      goPage(pageIndex + (e.key === 'PageDown' ? 1 : -1))
      e.preventDefault()
      return
    }
    switch (act) {
      case 'undo':
        if (busy || !histories.get(d.id)?.undo()) return
        break
      case 'redo':
        if (busy || !histories.get(d.id)?.redo()) return
        break
      case 'save':
        void saveDoc(d)
        break
      case 'saveAs':
        void saveDocAs(d)
        break
      case 'saveAll':
        void saveAll()
        break
      case 'copy':
        void copyDoc(d)
        break
      default:
        return
    }
    e.preventDefault()
  }

  // ---- the list: drag a document onto another to add it there ----------------

  let docDrag = $state<{ from: number; pointerId: number; x: number; y: number; moving: boolean; over: number | null } | null>(null)
  /** The click that ends a drag must not select the document. */
  let dragEnded = false

  function docDown(e: PointerEvent, i: number): void {
    if (e.button !== 0 || busy) return
    docDrag = { from: i, pointerId: e.pointerId, x: e.clientX, y: e.clientY, moving: false, over: null }
    ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  }

  function docMove(e: PointerEvent): void {
    if (!docDrag || e.pointerId !== docDrag.pointerId) return
    if (!docDrag.moving && Math.hypot(e.clientX - docDrag.x, e.clientY - docDrag.y) < 6) return
    docDrag.moving = true
    const over = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('[data-doc]')
    const i = over ? Number(over.dataset.doc) : null
    docDrag.over = i !== null && i !== docDrag.from ? i : null
  }

  function docUp(e: PointerEvent): void {
    if (!docDrag || e.pointerId !== docDrag.pointerId) return
    const { from, moving, over } = docDrag
    docDrag = null
    if (!moving) return
    dragEnded = true
    setTimeout(() => (dragEnded = false), 0)
    if (over !== null) joinDocs(from, over)
  }

  /** The pages of `from` (as its grid shows them) go to the end of `into`; `from` leaves the list. */
  function joinDocs(from: number, into: number): void {
    const a = docs[from]
    const b = docs[into]
    if (!a || !b || busy) return
    if (a.locked || a.unknown || b.locked || b.unknown) {
      toast(t('pdf.locked'))
      return
    }
    if (a.marks.length > 0 || a.areas.length > 0) {
      selectDoc(from)
      toast(t('pdf.applyFirst'))
      return
    }
    const entries = ($state.snapshot(a.plan) as PlanEntry[]).map((e) => ({ ...e, key: newKey() }))
    commit(b, () => {
      b.plan.push(...entries)
    })
    removeDoc(from)
    selectDoc(docs.indexOf(b))
    toast(t('pdf.joined', { from: a.name, into: b.name }))
  }

  function removeDoc(i: number): void {
    if (busy) return
    const [d] = docs.splice(i, 1)
    if (d) histories.delete(d.id)
    if (comparison && d && (comparison.a === d.id || comparison.b === d.id)) comparison = null
    if (selected >= docs.length) selected = Math.max(0, docs.length - 1)
  }

  function selectDoc(i: number): void {
    selected = i
    selectedPages = new Set()
    selectedMark = null
    pageIndex = 0
    crop = null
    unlockPassword = ''
  }

  function setNumber(e: Event, min: number, max: number, apply: (v: number) => void): void {
    const v = evalNumber((e.currentTarget as HTMLInputElement).value)
    if (Number.isFinite(v)) apply(Math.min(max, Math.max(min, v)))
  }

  const TEMPLATES = ['{n}', '{n} / {total}', 'pdf.numbers.page', 'pdf.numbers.pageOf'] as const
  function templateText(id: string): string {
    return id.startsWith('pdf.') ? t(id, { n: '{n}', total: '{total}' }) : id
  }
  const fonts: { value: PdfFont; label: string }[] = $derived((['sans', 'serif', 'mono', 'script'] as PdfFont[]).map((f) => ({ value: f, label: t(`pdf.font.${f}`) })))
</script>

<svelte:window onkeydowncapture={onKey} onpointerdown={(e) => { if (menu && !(e.target as Element).closest('.menu')) menu = null }} />

{#snippet number(label: string, value: number, min: number, max: number, apply: (v: number) => void)}
  <label class="field-row">
    <span class="small">{label}</span>
    <input class="field" type="text" inputmode="decimal" use:numeric {min} {max} {value} disabled={busy} onchange={(e) => setNumber(e, min, max, apply)} />
  </label>
{/snippet}

{#snippet color(label: string, value: [number, number, number], apply: (c: [number, number, number]) => void)}
  <label class="check">
    <input type="color" value={rgbToHex(value)} disabled={busy} onchange={(e) => apply(hexToRgb(e.currentTarget.value))} />
    {label}
  </label>
{/snippet}

{#snippet button(label: string, onclick: () => void, disabled = false)}
  <button class="btn primary run" disabled={busy || disabled} {onclick}>{label}</button>
{/snippet}

<div class="tool">
  <!-- documents -->
  <aside class="files">
    {#each docs as d, i (d.id)}
      {@const v = d.versions[d.at]!}
      <div
        class="file"
        class:active={i === selected}
        class:dragging={docDrag?.moving && docDrag.from === i}
        class:target={docDrag?.over === i}
        data-doc={i}
      >
        <button
          class="pick"
          onclick={() => dragEnded || selectDoc(i)}
          onpointerdown={(e) => docDown(e, i)}
          onpointermove={docMove}
          onpointerup={docUp}
          onpointercancel={() => (docDrag = null)}
        >
          <span class="thumb">
            {#if thumbs[`${THUMB_DPI}|${v.path}`]?.[0]}
              <img src={ipc.fileUrl(thumbs[`${THUMB_DPI}|${v.path}`]![0]!)} alt="" />
            {:else}PDF{/if}
          </span>
          <span class="meta">
            <span class="fname">{d.name}</span>
            <span class="status small">
              {#if d.error}
                <span class="error-text">{errorText(d.error)}</span>
              {:else if d.locked}
                <span class="muted">{t('pdf.locked')}</span>
              {:else if d.unknown}
                <span class="muted">PDF</span>
              {:else}
                <span class="muted">{t('pdf.pageCount', { n: d.plan.length })}{d.at > 0 ? ` · ${t('pdf.edited')}` : ''}</span>
              {/if}
            </span>
          </span>
          {#if d.busy}<span class="bar" style="--p: {d.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeDoc(i)}>×</button>
      </div>
    {/each}
    {#if docs.length > 0}<AddFilesButton />{/if}
    {#if dropZone === 'new' && docs.length > 0}
      <div class="drop-veil" aria-hidden="true"><span>{t('pdf.drop.new')}</span></div>
    {/if}
  </aside>

  <!-- pages -->
  <main class="center" bind:this={centerEl}>
    {#if dropZone === 'open' && doc}
      <div class="drop-veil" aria-hidden="true"><span>{t('pdf.drop.into', { name: doc.name })}</span></div>
    {:else if dropZone === 'new' && docs.length === 0}
      <div class="drop-veil" aria-hidden="true"><span>{t('pdf.drop.new')}</span></div>
    {/if}
    {#if !hasMupdf}
      <div class="card">
        <p class="small">{t('pdf.needsMupdf')}</p>
        <PackCard id="mupdf" onChange={() => void packsChanged()} />
      </div>
    {:else if !doc}
      <div class="empty"><EmptyIntake /></div>
    {:else if doc.locked}
      <div class="card">
        <p class="big">{t('pdf.locked')}</p>
        <p class="small">{t('pdf.lockedTip')}</p>
      </div>
    {:else if action === 'compare' && comparison && compareDocs?.a && compareDocs.b}
      <CompareView
        comparison={comparison.result}
        thumbsA={thumbs[`${COMPARE_DPI}|${compareDocs.a.versions[compareDocs.a.at]!.path}`] ?? []}
        thumbsB={thumbs[`${COMPARE_DPI}|${compareDocs.b.versions[compareDocs.b.at]!.path}`] ?? []}
        nameA={compareDocs.a.name}
        nameB={compareDocs.b.name}
        focus={compareFocus}
      />
    {:else if pageMode && viewPage}
      <div class="pagebar">
        <button class="btn ghost" disabled={pageIndex <= 0} onclick={() => goPage(pageIndex - 1)} title="PageUp">‹</button>
        <span class="small mono">{t('pdf.pageOf', { n: pageIndex + 1, total: pageCount })}</span>
        <button class="btn ghost" disabled={pageIndex >= pageCount - 1} onclick={() => goPage(pageIndex + 1)} title="PageDown">›</button>
        {#if planDirty}<span class="small muted">{t('pdf.planPending')}</span>{/if}
      </div>
      <div class="view">
        {#if viewImage}
          <PageView
            image={viewImage}
            page={viewPage}
            index={pageIndex}
            tool={pageTool}
            marks={doc.marks}
            areas={doc.areas}
            bind:crop
            bind:selectedMark
            {newMark}
            place={action === 'sign' ? placeOnPage : placeForEdit}
            onAddMark={addMark}
            onChangeMark={changeMark}
            onAddArea={addArea}
            onRemoveArea={removeArea}
          />
        {:else}
          <p class="small muted loading">…</p>
        {/if}
      </div>
    {:else}
      <div class="gridwrap">
        <PageGrid
          bind:this={pageGrid}
          plan={doc.plan}
          bind:selected={selectedPages}
          {thumbOf}
          {pagesOf}
          disabled={busy}
          onMove={movePages}
          onOpen={openPage}
          onMenu={(index, x, y) => (menu = { index, x, y })}
          onAdd={() => void insertPdf(doc?.plan.length)}
          {fileDropAt}
        />
      </div>
    {/if}
    {#if menu}
      <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px" role="menu">
        <button role="menuitem" onclick={() => menuAction('open')}>{t('pdf.menu.open')}</button>
        <button role="menuitem" onclick={() => menuAction('left')}>{t('pdf.rotateLeft')}</button>
        <button role="menuitem" onclick={() => menuAction('right')}>{t('pdf.rotateRight')}</button>
        <button role="menuitem" onclick={() => menuAction('blank')}>{t('pdf.menu.blankAfter')}</button>
        <button role="menuitem" onclick={() => menuAction('extract')}>{t('pdf.extract')}</button>
        <button role="menuitem" class="danger" onclick={() => menuAction('delete')}>{t('pdf.delete')}</button>
      </div>
    {/if}
  </main>

  <!-- action -->
  <aside class="panel">
    {#if !doc}
      <p class="small muted">{t('pdf.intro')}</p>
    {:else if doc.locked}
      <p class="small">{t('pdf.unlock.tip')}</p>
      <label class="field-row">
        <span class="small">{t('pdf.password')}</span>
        <input class="field" type="password" bind:value={unlockPassword} disabled={busy} onkeydown={(e) => { if (e.key === 'Enter') void unlockLocked(doc) }} />
      </label>
      {@render button(t('pdf.unlock.run'), () => void unlockLocked(doc), !unlockPassword)}
      {#if doc.error}<p class="error-text small">{errorText(doc.error)}</p>{/if}
    {:else}
      {#each shownGroups as g (g.id)}
        <div class="group">
          <span class="small muted">{t(`pdf.group.${g.id}`)}</span>
          <div class="actions-grid">
            {#each g.actions as a (a)}
              <button class="btn chip" class:primary={a === action} disabled={busy} onclick={() => setAction(a)}>{t(`pdf.action.${a}`)}</button>
            {/each}
          </div>
        </div>
      {/each}

      <div class="options">
        {#if action !== 'organize'}<p class="small muted">{t(`pdf.about.${action}`)}</p>{/if}

        {#if action === 'organize'}
          <div class="row">
            <button class="btn" disabled={busy || selectedPages.size === 0} onclick={() => rotate(-90)}>↻ {t('pdf.rotateLeft')}</button>
            <button class="btn" disabled={busy || selectedPages.size === 0} onclick={() => rotate(90)}>↺ {t('pdf.rotateRight')}</button>
            <button class="btn" disabled={busy || selectedPages.size === 0} onclick={() => removePages()}>{t('pdf.delete')} <kbd>Del</kbd></button>
            <button class="btn" disabled={busy || selectedPages.size === 0} onclick={() => extractPages()}>{t('pdf.extract')}</button>
            <button class="btn" disabled={busy} onclick={() => insertBlank()}>{t('pdf.insertBlank')}</button>
          </div>
          <button class="btn ghost" disabled={busy} onclick={selectAll}>{t('pdf.selectAll')} <kbd>Ctrl+A</kbd></button>
          <p class="small muted">{t('pdf.organize.tip')}</p>
          {@render button(t('pdf.apply'), () => void applyPlan(doc), !planDirty)}
        {:else if action === 'merge'}
          {#if docs.length < 2}
            <p class="small">{t('pdf.merge.needTwo')}</p>
          {:else}
            <ol class="order small">
              {#each docs as d, i (d.id)}
                <li>
                  <span class="fname">{d.name}</span>
                  <span class="updown">
                    <button class="btn ghost" disabled={busy || i === 0} onclick={() => docs.splice(i - 1, 0, ...docs.splice(i, 1))}>↑</button>
                    <button class="btn ghost" disabled={busy || i === docs.length - 1} onclick={() => docs.splice(i + 1, 0, ...docs.splice(i, 1))}>↓</button>
                  </span>
                </li>
              {/each}
            </ol>
          {/if}
          {@render button(t('pdf.merge.run', { n: docs.length }), () => void merge(), docs.length < 2 || docs.some((d) => d.locked || d.unknown))}
        {:else if action === 'split'}
          <Dropdown
            label={t('pdf.split.mode')}
            value={splitMode}
            disabled={busy}
            options={(['ranges', 'every', 'each'] as PdfSplitMode[]).map((m) => ({ value: m, label: t(`pdf.split.${m}`) }))}
            onChange={(v) => (splitMode = v)}
          />
          {#if splitMode === 'ranges'}
            <label class="field-row">
              <span class="small">{t('pdf.split.rangesLabel')}</span>
              <input class="field" type="text" bind:value={splitRanges} placeholder="1-3, 5, 8-" disabled={busy} />
            </label>
          {:else if splitMode === 'every'}
            {@render number(t('pdf.split.everyLabel'), splitEvery, 1, 10000, (v) => (splitEvery = Math.round(v)))}
          {/if}
          {@render button(t('pdf.split.run'), () => void run((input) => ({ op: 'split', input, mode: splitMode, ranges: splitRanges, every: splitEvery }), 'split'))}
        {:else if action === 'repair'}
          {@render button(t('pdf.repair.run'), () => void repair())}
        {:else if action === 'pdfA'}
          {#if installed && !installed.has('ghostscript')}
            <PackCard id="ghostscript" onChange={() => void loadPacks()} />
          {/if}
          {@render button(t('pdf.pdfA.run'), () => void run((input) => ({ op: 'pdfA', input })), !!installed && !installed.has('ghostscript'))}
        {:else if action === 'ocr'}
          <div class="langs">
            {#each languages.filter((l) => l.installed) as l (l.code)}
              <label class="check small">
                <input
                  type="checkbox"
                  checked={chosenLanguages.includes(l.code)}
                  disabled={busy}
                  onchange={(e) => (chosenLanguages = e.currentTarget.checked ? [...chosenLanguages, l.code] : chosenLanguages.filter((c) => c !== l.code))}
                />
                {t(`pdf.lang.${l.code}`)}
              </label>
            {/each}
          </div>
          {#if !languages.some((l) => l.installed)}<p class="small">{t('pdf.ocr.noLanguages')}</p>{/if}
          <details>
            <summary class="small">{t('pdf.ocr.moreLanguages')}</summary>
            <div class="packs">
              {#each languages.filter((l) => !l.installed) as l (l.code)}
                <PackCard id={`ocr-${l.code}`} onChange={() => void loadPacks()} />
              {/each}
            </div>
          </details>
          <p class="small muted">{t('pdf.ocr.tip')}</p>
          {@render button(t('pdf.ocr.run'), () => void run((input) => ({ op: 'ocr', input, languages: [...chosenLanguages] })), chosenLanguages.length === 0)}
        {:else if action === 'pageNumbers'}
          <div class="field-row">
            <span class="small">{t('pdf.position')}</span>
            <PositionPicker value={numbers.position} disabled={busy} allowed={['topLeft', 'top', 'topRight', 'bottomLeft', 'bottom', 'bottomRight']} onChange={(p) => (numbers.position = p)} />
          </div>
          <Dropdown
            label={t('pdf.numbers.format')}
            value={TEMPLATES.find((x) => templateText(x) === numbers.template) ?? 'custom'}
            disabled={busy}
            options={[...TEMPLATES.map((x) => ({ value: x as string, label: templateText(x).replace('{n}', '1').replace('{total}', '9') })), { value: 'custom', label: t('pdf.numbers.custom') }]}
            onChange={(v) => { if (v !== 'custom') numbers.template = templateText(v) }}
          />
          <label class="field-row">
            <span class="small">{t('pdf.numbers.template')}</span>
            <input class="field" type="text" bind:value={numbers.template} disabled={busy} />
          </label>
          <div class="row">
            {@render number(t('pdf.size'), numbers.size, 4, 200, (v) => (numbers.size = v))}
            {@render number(t('pdf.numbers.start'), numbers.start, 0, 100000, (v) => (numbers.start = Math.round(v)))}
            {@render number(t('pdf.fromPage'), numbers.range.from, 1, 100000, (v) => (numbers.range.from = Math.round(v)))}
            {@render number(t('pdf.margin'), numbers.margin, 0, 300, (v) => (numbers.margin = v))}
          </div>
          <Dropdown label={t('pdf.font')} value={numbers.font} disabled={busy} options={fonts} onChange={(v) => (numbers.font = v)} />
          {@render color(t('pdf.color'), numbers.color, (c) => (numbers.color = c))}
          {@render button(t('pdf.numbers.run'), () => void run((input) => ({ op: 'pageNumbers', input, params: $state.snapshot(numbers) as PdfNumberParams })))}
        {:else if action === 'watermark'}
          <Dropdown
            label={t('pdf.watermark.kind')}
            value={watermarkKind}
            disabled={busy}
            options={[{ value: 'text', label: t('pdf.watermark.text') }, { value: 'image', label: t('pdf.watermark.image') }]}
            onChange={(v) => (watermarkKind = v as 'text' | 'image')}
          />
          {#if watermarkKind === 'text'}
            <label class="field-row">
              <span class="small">{t('pdf.watermark.text')}</span>
              <input class="field" type="text" bind:value={watermark.text} disabled={busy} />
            </label>
            <div class="row">
              {@render number(t('pdf.size'), watermark.size, 4, 400, (v) => (watermark.size = v))}
              <Dropdown label={t('pdf.font')} value={watermark.font} disabled={busy} options={fonts} onChange={(v) => (watermark.font = v)} />
            </div>
            {@render color(t('pdf.color'), watermark.color, (c) => (watermark.color = c))}
          {:else}
            <button class="btn" disabled={busy} onclick={async () => { const p = await pickImage(); if (p) watermark.image = p.path }}>{watermark.image ? watermark.image.split(/[\\/]/).pop() : t('pdf.chooseImage')}</button>
            {@render number(t('pdf.watermark.scale'), Math.round(watermark.scale * 100), 1, 100, (v) => (watermark.scale = v / 100))}
          {/if}
          <label class="field-row">
            <span class="row-head small">{t('pdf.opacity')} <span class="mono">{Math.round(watermark.opacity * 100)}%</span></span>
            <input type="range" min="5" max="100" value={Math.round(watermark.opacity * 100)} disabled={busy} oninput={(e) => (watermark.opacity = e.currentTarget.valueAsNumber / 100)} />
          </label>
          <div class="row">
            {@render number(t('pdf.rotation'), watermark.rotation, -360, 360, (v) => (watermark.rotation = v))}
            {@render number(t('pdf.fromPage'), watermark.range.from, 1, 100000, (v) => (watermark.range.from = Math.round(v)))}
          </div>
          <label class="check small"><input type="checkbox" bind:checked={watermark.tile} disabled={busy} /> {t('pdf.watermark.tile')}</label>
          {#if !watermark.tile}
            <div class="field-row">
              <span class="small">{t('pdf.position')}</span>
              <PositionPicker value={watermark.position} disabled={busy} onChange={(p) => (watermark.position = p)} />
            </div>
          {/if}
          {@render button(t('pdf.watermark.run'), () => void run((input) => {
            const params = $state.snapshot(watermark) as PdfWatermarkParams
            if (watermarkKind === 'text') params.image = null
            else if (!params.image) return null
            return { op: 'watermark', input, params }
          }), watermarkKind === 'image' && !watermark.image)}
        {:else if action === 'crop'}
          <p class="small">{crop ? t('pdf.crop.size', { w: Math.round((crop[2] - crop[0]) * (viewPage?.width ?? 0)), h: Math.round((crop[3] - crop[1]) * (viewPage?.height ?? 0)) }) : t('pdf.crop.draw')}</p>
          <Dropdown
            label={t('pdf.crop.scope')}
            value={cropScope}
            disabled={busy}
            options={[{ value: 'all', label: t('pdf.crop.all') }, { value: 'page', label: t('pdf.crop.page') }, { value: 'selected', label: t('pdf.crop.selected', { n: selectedIndices.length }) }]}
            onChange={(v) => (cropScope = v as 'page' | 'all' | 'selected')}
          />
          {#if crop}<button class="btn ghost" onclick={() => (crop = null)}>{t('pdf.crop.clear')}</button>{/if}
          {@render button(t('pdf.crop.run'), applyCrop, !crop)}
        {:else if action === 'edit'}
          <div class="tools">
            {#each (['select', 'text', 'rect', 'ellipse', 'line', 'ink'] as PageTool[]) as tool (tool)}
              <button class="btn chip" class:primary={pageTool === tool} disabled={busy} onclick={() => (pageTool = tool)}>{t(`pdf.tool.${tool}`)}</button>
            {/each}
            <button class="btn chip" class:primary={pageTool === 'place'} disabled={busy} onclick={placeImage}>{t('pdf.tool.image')}</button>
          </div>
          {#if mark}
            {#if mark.kind === 'text'}
              <label class="field-row">
                <span class="small">{t('pdf.edit.text')}</span>
                <textarea id="pdf-mark-text" class="field" rows="2" value={mark.text} disabled={busy} oninput={(e) => editMark({ text: e.currentTarget.value })}></textarea>
              </label>
              <div class="row">
                {@render number(t('pdf.size'), mark.size, 4, 400, (v) => editMark({ size: v }))}
                <Dropdown label={t('pdf.font')} value={mark.font} disabled={busy} options={fonts} onChange={(v) => editMark({ font: v })} />
              </div>
            {/if}
            {#if 'color' in mark}{@render color(t('pdf.color'), mark.color, (c) => editMark({ color: c }))}{/if}
            {#if 'stroke' in mark && mark.stroke}{@render color(t('pdf.color'), mark.stroke, (c) => editMark({ stroke: c }))}{/if}
            <label class="field-row">
              <span class="row-head small">{t('pdf.opacity')} <span class="mono">{Math.round(mark.opacity * 100)}%</span></span>
              <input type="range" min="5" max="100" value={Math.round(mark.opacity * 100)} disabled={busy} onchange={(e) => editMark({ opacity: e.currentTarget.valueAsNumber / 100 })} />
            </label>
            <button class="btn" disabled={busy} onclick={deleteMark}>{t('pdf.edit.deleteMark')} <kbd>Del</kbd></button>
          {:else}
            {@render color(t('pdf.color'), style.color, (c) => (style.color = c))}
            <div class="row">
              {@render number(t('pdf.size'), style.size, 4, 400, (v) => (style.size = v))}
              {@render number(t('pdf.lineWidth'), style.lineWidth, 0.25, 50, (v) => (style.lineWidth = v))}
            </div>
            <Dropdown label={t('pdf.font')} value={style.font} disabled={busy} options={fonts} onChange={(v) => (style.font = v)} />
            <label class="check small"><input type="checkbox" bind:checked={style.fill} disabled={busy} /> {t('pdf.edit.fill')}</label>
            {#if style.fill}{@render color(t('pdf.edit.fillColor'), style.fillColor, (c) => (style.fillColor = c))}{/if}
          {/if}
          <p class="small muted">{t('pdf.edit.count', { n: doc.marks.length })}</p>
          {@render button(t('pdf.apply'), applyMarks, doc.marks.length === 0)}
        {:else if action === 'sign'}
          <Dropdown
            label={t('pdf.sign.kind')}
            value={signKind}
            disabled={busy}
            options={(['draw', 'type', 'image'] as const).map((k) => ({ value: k, label: t(`pdf.sign.${k}`) }))}
            onChange={(v) => { signKind = v; placing = 'signature' }}
          />
          {#if signKind === 'draw'}
            <SignaturePad bind:strokes={signStrokes} color={rgbToHex(signColor)} />
          {:else if signKind === 'type'}
            <input class="field signature" type="text" bind:value={signName} placeholder={t('pdf.sign.namePlaceholder')} disabled={busy} />
          {:else}
            <button class="btn" disabled={busy} onclick={async () => (signImage = await pickImage())}>{signImage ? signImage.path.split(/[\\/]/).pop() : t('pdf.chooseImage')}</button>
          {/if}
          {@render color(t('pdf.color'), signColor, (c) => (signColor = c))}
          <button class="btn" class:primary={placing === 'signature' || placing === null} disabled={busy} onclick={() => { placing = 'signature'; pageTool = 'place' }}>{t('pdf.sign.place')}</button>
          <div class="row">
            <button class="btn" class:primary={placing === 'date'} disabled={busy} onclick={() => { placing = 'date'; pageTool = 'place' }}>{t('pdf.sign.date')}</button>
            <input class="field" type="text" bind:value={initials} placeholder={t('pdf.sign.initials')} disabled={busy} onfocus={() => { placing = 'initials'; pageTool = 'place' }} />
          </div>
          <button class="btn ghost" class:primary={pageTool === 'select'} disabled={busy} onclick={() => (pageTool = pageTool === 'select' ? 'place' : 'select')}>{t('pdf.tool.select')}</button>
          {#if mark}<button class="btn" disabled={busy} onclick={deleteMark}>{t('pdf.edit.deleteMark')} <kbd>Del</kbd></button>{/if}
          <p class="small muted">{t('pdf.sign.tip')}</p>
          {@render button(t('pdf.apply'), applyMarks, doc.marks.length === 0)}
        {:else if action === 'redact'}
          <p class="small">{t('pdf.redact.count', { n: doc.areas.length })}</p>
          {#if doc.areas.length > 0}<button class="btn ghost" disabled={busy} onclick={() => commit(doc, () => (doc.areas = []))}>{t('pdf.redact.clear')}</button>{/if}
          {@render button(t('pdf.redact.run'), applyRedaction, doc.areas.length === 0)}
        {:else if action === 'protect'}
          <label class="field-row">
            <span class="small">{t('pdf.protect.user')}</span>
            <input class="field" type="password" bind:value={protect.userPassword} disabled={busy} />
          </label>
          <label class="field-row">
            <span class="small">{t('pdf.protect.owner')}</span>
            <input class="field" type="password" bind:value={protect.ownerPassword} disabled={busy} />
          </label>
          <label class="check small"><input type="checkbox" bind:checked={protect.allowPrint} disabled={busy} /> {t('pdf.protect.print')}</label>
          <label class="check small"><input type="checkbox" bind:checked={protect.allowCopy} disabled={busy} /> {t('pdf.protect.copy')}</label>
          <label class="check small"><input type="checkbox" bind:checked={protect.allowEdit} disabled={busy} /> {t('pdf.protect.edit')}</label>
          {@render button(t('pdf.protect.run'), () => void run((input) => ({ op: 'protect', input, ...$state.snapshot(protect) }), 'protect'))}
        {:else if action === 'unlock'}
          <label class="field-row">
            <span class="small">{t('pdf.password')}</span>
            <input class="field" type="password" bind:value={unlockPassword} disabled={busy} />
          </label>
          {@render button(t('pdf.unlock.run'), () => void run((input) => ({ op: 'unlock', input, password: unlockPassword })).then((ok) => { if (ok && doc) doc.encrypted = false }))}
        {:else if action === 'compare'}
          {#if docs.length < 2}
            <p class="small">{t('pdf.compare.needTwo')}</p>
          {:else}
            <Dropdown
              label={t('pdf.compare.with')}
              value={String(compareWith ?? '')}
              disabled={busy}
              options={docs.filter((d) => d !== doc).map((d) => ({ value: String(d.id), label: d.name }))}
              onChange={(v) => (compareWith = Number(v))}
            />
            {@render button(t('pdf.compare.run'), () => void compare(), compareWith === null)}
            {#if comparison && comparison.a === doc.id}
              <p class="small">{t('pdf.compare.summary', { removed: comparison.result.removed.length, added: comparison.result.added.length })}</p>
              <ul class="changes small">
                {#each comparison.result.removed as c, k (k)}
                  <li><button class="change removed" onclick={() => (compareFocus = { side: 'a', change: c })}>− {c.page + 1}: {c.line.text}</button></li>
                {/each}
                {#each comparison.result.added as c, k (k)}
                  <li><button class="change added" onclick={() => (compareFocus = { side: 'b', change: c })}>+ {c.page + 1}: {c.line.text}</button></li>
                {/each}
              </ul>
            {/if}
          {/if}
        {/if}
      </div>

      {#if activeJob}
        <JobProgress fileName={activeJob.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}
      {#if doc.error}
        <p class="error-text small">{errorText(doc.error)}</p>
      {/if}

      {#if doc.exported}
        {@const ex = doc.exported}
        <div class="result">
          <span class="small">{ex.kind === 'split' ? t('pdf.split.result', { n: ex.parts, size: formatBytes(ex.bytes) }) : t('pdf.protect.result', { size: formatBytes(ex.bytes) })}</span>
          <div class="actions">
            <button class="btn primary" disabled={busy} onclick={() => saveFile(ex.path, doc, (p) => (doc.exportSavedPath = p))}>{t('action.save')}</button>
            <button class="btn" disabled={busy} onclick={() => saveAsFile(ex.path, doc, (p) => (doc.exportSavedPath = p))}>{t('action.saveAs')}</button>
            {#if doc.exportSavedPath}<button class="btn" onclick={() => showInFolder(doc.exportSavedPath!)}>{t('action.showInFolder')}</button>{/if}
          </div>
        </div>
      {/if}

      {#if modified}
        <div class="result">
          <span class="small">
            {t('pdf.pageCount', { n: doc.plan.length }) + (planDirty ? '' : ` · ${t('pdf.version', { n: doc.at })}`)}
          </span>
          <div class="actions">
            <button class="btn primary" disabled={busy || pending} onclick={() => saveDoc(doc)}>{t('action.save')} <kbd>Ctrl+S</kbd></button>
            <button class="btn" disabled={busy || pending} onclick={() => saveDocAs(doc)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={busy || pending} onclick={() => copyDoc(doc)}>{t('action.copy')} <kbd>Ctrl+C</kbd></button>
            {#if doc.savedPath}<button class="btn" onclick={() => showInFolder(doc.savedPath!)}>{t('action.showInFolder')}</button>{/if}
            {#if docs.length > 1}<button class="btn" disabled={busy} onclick={saveAll}>{t('action.saveAll')} <kbd>Ctrl+Alt+S</kbd></button>{/if}
          </div>
          {#if pending}<p class="small muted">{t('pdf.applyFirst')}</p>{/if}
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

  .drop-veil {
    position: absolute;
    inset: 6px;
    z-index: 5;
    display: grid;
    place-items: end center;
    padding-bottom: 24px;
    border: 2px dashed var(--accent);
    border-radius: var(--r-lg);
    background: var(--accent-soft);
    pointer-events: none;
  }

  .drop-veil span {
    max-width: 90%;
    padding: 6px 12px;
    border-radius: var(--r-md);
    background: var(--surface-3);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
    text-align: center;
  }

  .files {
    position: relative;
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

  .file.dragging {
    opacity: 0.4;
  }

  .file.target {
    border-color: var(--accent);
    border-style: dashed;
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
    touch-action: none;
  }

  .thumb {
    display: grid;
    flex: none;
    place-items: center;
    width: 40px;
    height: 40px;
    overflow: hidden;
    border-radius: var(--r-sm);
    background: var(--surface-2);
    font-size: var(--fs-2xs);
    color: var(--text-2);
  }

  .thumb img {
    max-width: 100%;
    max-height: 100%;
    background: var(--pdf-paper);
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

  .center {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .gridwrap {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .pagebar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--border-1);
  }

  .view {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .loading {
    margin: auto;
    padding: 24px;
    text-align: center;
  }

  .empty {
    margin: auto;
    max-width: 280px;
    text-align: center;
  }

  .card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    max-width: 420px;
    margin: auto;
    padding: 24px 32px;
    border: 1px solid var(--border-1);
    border-radius: var(--r-lg);
    background: var(--surface-1);
    text-align: center;
  }

  .big {
    font-size: var(--fs-xl);
  }

  .menu {
    position: fixed;
    z-index: 20;
    display: flex;
    flex-direction: column;
    min-width: 180px;
    padding: 4px;
    border: 1px solid var(--border-2);
    border-radius: var(--r-md);
    background: var(--surface-1);
    box-shadow: var(--pdf-paper-shadow);
  }

  .menu button {
    padding: 6px 10px;
    border: 0;
    border-radius: var(--r-sm);
    background: none;
    color: var(--text-1);
    text-align: start;
    cursor: pointer;
  }

  .menu button:hover {
    background: var(--hover);
  }

  .menu .danger {
    color: var(--danger);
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

  .panel > :global(*) {
    flex-shrink: 0;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .actions-grid,
  .tools {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 6px;
  }

  .chip {
    padding: 0 6px;
    font-size: var(--fs-sm);
  }

  .options {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 12px;
    border-top: 1px solid var(--border-1);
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

  textarea.field {
    resize: vertical;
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

  input[type='color'] {
    width: 28px;
    height: 22px;
    padding: 0;
    border: 1px solid var(--border-2);
    border-radius: var(--r-xs);
    background: none;
  }

  .signature {
    font-family: 'Segoe Script', 'Ink Free', cursive;
    font-size: var(--fs-lg);
  }

  .langs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
  }

  .packs {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 8px;
  }

  details summary {
    cursor: pointer;
  }

  .order {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding-inline-start: 20px;
  }

  .order li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .updown {
    display: flex;
    flex: none;
  }

  .updown .btn {
    height: 24px;
    padding: 0 6px;
  }

  .changes {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 260px;
    margin: 0;
    padding: 0;
    overflow: auto;
    list-style: none;
  }

  .change {
    width: 100%;
    overflow: hidden;
    padding: 3px 6px;
    border: 0;
    border-radius: var(--r-xs);
    color: var(--text-1);
    text-align: start;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }

  .change.removed {
    background: var(--pdf-removed);
  }

  .change.added {
    background: var(--pdf-added);
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  .run {
    margin-top: 4px;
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
</style>
