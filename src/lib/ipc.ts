// The only module that imports @tauri-apps/api/core for commands. Mirrors
// src-tauri/src/commands.rs exactly: command names and camelCase argument
// names. Change the Rust side, change this file.

import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

import {
  type EditorFilter,
  type OpenedProject,
  type OpenedPsd,
  type ProjectManifest,
  EVENTS,
  type BatchPlan,
  type QuickSnapshot,
  type McpClientStatus,
  type Win11MenuStatus,
  type OcrLanguage,
  type PdfComparison,
  type PdfInfo,
  type PdfOp,
  type PdfStaged,
  type AnimationInfo,
  type MediaInfo,
  type CompressDefaults,
  type CompressParams,
  type PackInfo,
  type PackManifest,
  type UpscaleModel,
  type UpscaleParams,
  type NobgMask,
  type NobgParams,
  type NobgStroke,
  type RepixEdit,
  type RepixParams,
  type RepixResult,
  type RipParams,
  type TextImageParams,
  type TextParams,
  type TextPreset,
  type TextMixMode,
  type TextStyled,
  type IcoEntry,
  type MetadataReport,
  type PaletteColor,
  type SimilarColors,
  type AsciiFont,
  type AsciiParams,
  type AsciiResult,
  type Atlas,
  type ConvertParams,
  type ConvertTarget,
  type FormatGroup,
  type JsonFormat,
  type PackParams,
  type PackResult,
  type SliceParams,
  type SliceResult,
  type SpriteRect,
  type PaletteParams,
  type StripParams,
  type IcoParams,
  type IcoResult,
  type CropStretchParams,
  type FileInfo,
  type JobProgress,
  type LaunchRequest,
  type MoryError,
  type SaveOutcome,
  type Settings,
  type StagedResult,
  type FontFormat,
  type FontProject,
  type FontTextPng,
  type ToolId,
  type ToolInfo,
  type UpdateInfo,
  type DownloadEngine,
  type DownloadParams,
  type DownloadProgress,
  type LinkInfo,
} from './types'

export type { UnlistenFn }

// ---- tools, settings, launch ------------------------------------------------

export const listTools = () => invoke<ToolInfo[]>('list_tools')
export const getSettings = () => invoke<Settings>('get_settings')
export const getSystemLanguages = () => invoke<string[]>('get_system_languages')
export const setSettings = (settings: Settings) => invoke<void>('set_settings', { settings })
export const defaultOutputFolder = () => invoke<string>('default_output_folder')
/** Launch batches that arrived before the frontend listened. */
export const takeInitialLaunch = () => invoke<LaunchRequest[]>('take_initial_launch')

export function onLaunchRequest(cb: (req: LaunchRequest) => void): Promise<UnlistenFn> {
  return listen<LaunchRequest>(EVENTS.launchRequest, (e) => cb(e.payload))
}

/** An action picked in the macOS menu bar (`"settings"`). */
export function onMenuAction(cb: (action: string) => void): Promise<UnlistenFn> {
  return listen<string>(EVENTS.menuAction, (e) => cb(e.payload))
}

// ---- files ------------------------------------------------------------------

export const probeFiles = (paths: string[]) => invoke<FileInfo[]>('probe_files', { paths })

/** A URL the WebView can show directly (asset protocol). No bytes over IPC. */
export const fileUrl = (path: string) => convertFileSrc(path)

// ---- jobs -------------------------------------------------------------------

let jobCounter = 0
export const newJobId = (scope: ToolId | `pack-${string}` | 'update' | 'self-test') => `${scope}-${Date.now()}-${++jobCounter}`

/** The newer version, or null when this one is the newest (D-100). */
export const updateCheck = () => invoke<UpdateInfo | null>('update_check')
/** Downloads what the last check found and verifies its signature. */
export const updateDownload = (jobId: string) => invoke<void>('update_download', { jobId })
/** Starts the downloaded installer and closes the app. */
export const updateApply = () => invoke<void>('update_apply')

export const cancelJob = (jobId: string) => invoke<void>('cancel_job', { jobId })
export const selfTestWindow = () => invoke<boolean>('self_test_window')
export const runSelfTest = (jobId: string, frontend: Record<string, unknown>) =>
  invoke<{ path: string; passed: boolean }>('run_self_test', { jobId, frontend })

/** The quick-action progress window asks for its batch (the window's label picks it). */
export const quickSnapshot = () => invoke<QuickSnapshot | null>('quick_snapshot')
export const quickCancel = () => invoke<void>('quick_cancel')

/** The Windows 11 short-menu package; switching it asks for administrator rights. */
export const win11MenuStatus = () => invoke<Win11MenuStatus>('win11_menu_status')
export const setWin11Menu = (on: boolean) => invoke<Win11MenuStatus>('set_win11_menu', { on })
export const mcpCommand = () => invoke<string>('mcp_command')
export const mcpClients = () => invoke<McpClientStatus[]>('mcp_clients')
export const mcpConfigure = (id: string, on: boolean) => invoke<McpClientStatus[]>('mcp_configure', { id, on })

/** How a batch runs here: each file's lane and the lane sizes (Phase 12). */
export const batchPlan = (tool: ToolId, files: { path: string; target: string | null }[]) =>
  invoke<BatchPlan>('batch_plan', { tool, files })

export function onJobProgress(cb: (p: JobProgress) => void): Promise<UnlistenFn> {
  return listen<JobProgress>(EVENTS.jobProgress, (e) => cb(e.payload))
}

export const cropStretch = (jobId: string, input: string, params: CropStretchParams) =>
  invoke<StagedResult>('crop_stretch', { jobId, input, params })

export interface LoopCandidate {
  startMs: number
  endMs: number
  /** 100: the seam is at most half an ordinary step between frames. */
  quality: number
}

/** Stretches of a video that can repeat without a visible jump, best first. */
export const findVideoLoops = (jobId: string, input: string) =>
  invoke<LoopCandidate[]>('find_video_loops', { jobId, input })

/** Frame timing for the timeline; null for still images. */
export const compressImage = (jobId: string, input: string, params: CompressParams) =>
  invoke<StagedResult>('compress_image', { jobId, input, params })

export const compressDefaults = (strength: number) => invoke<CompressDefaults>('compress_defaults', { strength })

export const textureRip = (jobId: string, input: string, params: RipParams) =>
  invoke<StagedResult>('texture_rip', { jobId, input, params })

export const icoGenerate = (jobId: string, input: string, params: IcoParams) =>
  invoke<IcoResult>('ico_generate', { jobId, input, params })

/** The generated file and one PNG for each size, saved together. */
export const saveIcoBundle = (args: {
  staged: string
  source: string
  previews: IcoResult['previews']
  dest: string | null
  overwrite: boolean
}) => invoke<SaveOutcome>('save_ico_bundle', args)

/** Every image inside an .ico / .cur, each as a staged PNG. */
export const icoEntries = (path: string) => invoke<IcoEntry[]>('ico_entries', { path })

/** Every text style, in display order. */
export const textStyles = () => invoke<TextPreset[]>('text_styles')

/** The text in every style at once. */
export const styleText = (text: string, params: TextParams) => invoke<TextStyled[]>('style_text', { text, params })
export const styleMix = (text: string, styles: string[], mode: TextMixMode, params: TextParams) =>
  invoke<string>('style_mix', { text, styles, mode, params })

/** Styled text drawn into a staged PNG. */
export const textRender = (text: string, params: TextImageParams) =>
  invoke<StagedResult>('text_render', { text, params })

/** Installed font families, the monospaced ones first. */
export const asciiFonts = () => invoke<AsciiFont[]>('ascii_fonts')

/** A picture as characters: a staged file and the text. */
export const asciiMake = (jobId: string, input: string, params: AsciiParams, ext: 'png' | 'txt' | 'html') =>
  invoke<AsciiResult>('ascii_make', { jobId, input, params, ext })

/** Every format the converter writes, in display order. */
export const convertFormats = () => invoke<FormatGroup[]>('convert_formats')

/** Formats a file with this extension converts into; empty = not supported yet. */
export const convertTargets = (ext: string) => invoke<ConvertTarget[]>('convert_targets', { ext })

export const convertFile = (jobId: string, input: string, target: string, params: ConvertParams) =>
  invoke<StagedResult>('convert_file', { jobId, input, target, params })

export const spriteSliceRects = (path: string, params: SliceParams) =>
  invoke<SpriteRect[]>('sprite_slice_rects', { path, params })

export const spriteSlice = (jobId: string, input: string, params: SliceParams) =>
  invoke<SliceResult>('sprite_slice', { jobId, input, params })

export const spritePack = (jobId: string, inputs: string[], params: PackParams) =>
  invoke<PackResult>('sprite_pack', { jobId, inputs, params })

/** Writes the atlas next to a saved sheet; returns the JSON's path. */
export const spriteWriteJson = (png: string, atlas: Atlas, format: JsonFormat) =>
  invoke<string>('sprite_write_json', { png, atlas, format })

export const colorPalette = (jobId: string, input: string, params: PaletteParams) =>
  invoke<PaletteColor[]>('color_palette', { jobId, input, params })

/** The palette as a staged file in `format` (png, gpl, ase, hex, css, json). */
export const colorSimilar = (jobId: string, input: string, rgb: [number, number, number], count: number) =>
  invoke<SimilarColors>('color_similar', { jobId, input, rgb, count })

export const paletteExport = (colors: PaletteColor[], name: string, format: string) =>
  invoke<StagedResult>('palette_export', { colors, name, format })

/** Hides the window, snapshots every monitor, returns the staged PNG. */
export const captureScreen = () => invoke<string>('capture_screen')

export const metadataRead = (path: string) => invoke<MetadataReport>('metadata_read', { path })

export const metadataStrip = (jobId: string, input: string, params: StripParams) =>
  invoke<StagedResult>('metadata_strip', { jobId, input, params })

/** Writes the report of `path` as JSON to `dest` (picked in a Save dialog). */
export const metadataExport = (path: string, dest: string) => invoke<void>('metadata_export', { path, dest })

export const listPacks = () => invoke<PackInfo[]>('list_packs')

export const installPack = (jobId: string, id: string) => invoke<PackManifest>('install_pack', { jobId, id })

export const installPackFile = (jobId: string, path: string) =>
  invoke<PackManifest>('install_pack_file', { jobId, path })

export const removePack = (id: string) => invoke<void>('remove_pack', { id })

export const upscaleModels = () => invoke<UpscaleModel[]>('upscale_models')

export const upscaleImage = (jobId: string, input: string, params: UpscaleParams) =>
  invoke<StagedResult>('upscale_image', { jobId, input, params })

export const removeBgMask = (jobId: string, input: string) =>
  invoke<NobgMask>('remove_bg_mask', { jobId, input })

export const removeBgRender = (jobId: string, input: string, mask: string, params: NobgParams) =>
  invoke<StagedResult>('remove_bg_render', { jobId, input, mask, params })

/** Quick preview right after a stroke: a small picture in staging. */
export const removeBgPreview = (jobId: string, input: string, mask: string, params: NobgParams) =>
  invoke<string>('remove_bg_preview', { jobId, input, mask, params })

/** What a stroke still being drawn would change, tinted `colour`; null: nothing. */
export const removeBgZone = (
  jobId: string,
  input: string,
  mask: string,
  strokes: NobgStroke[],
  stroke: NobgStroke,
  colour: [number, number, number],
) => invoke<string | null>('remove_bg_zone', { jobId, input, mask, strokes, stroke, colour })

/** Opens the picture for brushing ahead of the first stroke. */
export const removeBgPrepare = (input: string, mask: string) => invoke<void>('remove_bg_prepare', { input, mask })

export const repixRender = (jobId: string, input: string, mask: string | null, params: RepixParams) =>
  invoke<RepixResult>('repix_render', { jobId, input, mask, params })

export const repixEdit = (base: string, edits: RepixEdit[]) => invoke<StagedResult>('repix_edit', { base, edits })

export const probeAnimation = (path: string) => invoke<AnimationInfo | null>('probe_animation', { path })
export const probeMedia = (path: string) => invoke<MediaInfo>('probe_media', { path })
export const videoFrame = (path: string, atMs: number) => invoke<string>('video_frame', { path, atMs })
export const videoStrip = (path: string, durationMs: number, count: number) =>
  invoke<string[]>('video_strip', { path, durationMs, count })

/** Bounding box of non-transparent pixels; null if fully transparent or opaque. */
// ---- PDF Editor -------------------------------------------------------------

export const pdfInfo = (path: string, password: string | null = null) => invoke<PdfInfo>('pdf_info', { path, password })
/** Page pictures: all pages, or one (0-based `page`) for the page view. */
export const pdfRender = (jobId: string, path: string, dpi: number, page: number | null = null) =>
  invoke<string[]>('pdf_render', { jobId, path, dpi, page })
export const pdfEdit = (jobId: string, op: PdfOp) => invoke<PdfStaged>('pdf_edit', { jobId, op })
export const pdfCompare = (jobId: string, a: string, b: string) => invoke<PdfComparison>('pdf_compare', { jobId, a, b })
export const pdfLanguages = () => invoke<OcrLanguage[]>('pdf_languages')

// ---- saving -----------------------------------------------------------------

export const saveResult = (args: {
  staged: string
  source: string | null
  tool: ToolId
  width: number | null
  height: number | null
  overwrite: boolean
  /** A batch saving as it goes: "ask" adds a number instead of asking. */
  unattended?: boolean
}) => invoke<SaveOutcome>('save_result', args)

export const saveResultTo = (staged: string, dest: string) => invoke<string>('save_result_to', { staged, dest })

// ---- clipboard --------------------------------------------------------------

export const copyImageToClipboard = (path: string) => invoke<void>('copy_image_to_clipboard', { path })
export const pasteFromClipboard = () => invoke<string[]>('paste_from_clipboard')
export const copyTextToClipboard = (text: string) => invoke<void>('copy_text_to_clipboard', { text })
export const beginDrag = (path: string) => invoke<void>('begin_drag', { path })

// ---- errors -----------------------------------------------------------------

/** Commands reject with `{ code, message }`; anything else is wrapped. */
export function asMoryError(e: unknown): MoryError {
  if (e && typeof e === 'object' && 'code' in e && 'message' in e) {
    return { code: String((e as MoryError).code), message: String((e as MoryError).message) }
  }
  return { code: 'other', message: String(e) }
}

// ---- Editor -----------------------------------------------------------------

export async function editorPutPng(blob: Blob, name: string): Promise<string> {
  // A header takes only Latin-1: "Фон.png" goes percent-encoded (editor.rs decodes it).
  return invoke<string>('editor_put_png', new Uint8Array(await blob.arrayBuffer()), { headers: { 'x-name': encodeURIComponent(name) } })
}

export const editorFilter = (jobId: string, input: string, selection: string | null, filter: EditorFilter) =>
  invoke<string>('editor_filter', { jobId, input, selection, filter })

/** Live effect layers: raw RGBA both ways, cancellable with `cancelJob(jobId)` (D-062). */
export async function editorFilterRaw(jobId: string, image: ImageData, filter: EditorFilter): Promise<Uint8ClampedArray<ArrayBuffer>> {
  const out = await invoke<ArrayBuffer>('editor_filter_raw', new Uint8Array(image.data.buffer, image.data.byteOffset, image.data.byteLength), {
    headers: { 'x-width': String(image.width), 'x-height': String(image.height), 'x-filter': JSON.stringify(filter), 'x-job': jobId },
  })
  return new Uint8ClampedArray(out)
}

/** One styled layer drawn by Rust (D-093): the backdrop and the layer's pixels over one region, back the region composited. */
export async function editorStyleRaw(
  jobId: string,
  req: {
    x: number
    y: number
    width: number
    height: number
    backdrop: Uint8ClampedArray
    layer: Uint8ClampedArray
    spec: string
    pixelsKey?: string
    pixelsRect?: { x: number; y: number; width: number; height: number }
    /** Below 1: a preview that much smaller than the document (rects in its pixels). */
    scale?: number
  },
): Promise<Uint8ClampedArray<ArrayBuffer>> {
  // With `pixelsKey` Rust keeps the pixels (over `pixelsRect`, which holds the region); empty
  // `backdrop` and `layer` then reuse them, and an empty answer says they are gone (editor.rs,
  // `STYLE_PIXELS`).
  const sent = req.pixelsRect
  // The style goes in the body, not a header: a pattern's file path may not be ASCII.
  const spec = new TextEncoder().encode(req.spec)
  const body = new Uint8Array(4 + spec.length + req.backdrop.length + req.layer.length)
  new DataView(body.buffer).setUint32(0, spec.length, true)
  body.set(spec, 4)
  body.set(req.backdrop, 4 + spec.length)
  body.set(req.layer, 4 + spec.length + req.backdrop.length)
  const out = await invoke<ArrayBuffer>('editor_style_raw', body, {
    headers: { 'x-width': String(req.width), 'x-height': String(req.height), 'x-x': String(req.x), 'x-y': String(req.y), 'x-bounds': '0,0,0,0', 'x-job': jobId, 'x-pixels-key': req.pixelsKey ?? '', 'x-pixels-rect': sent ? `${sent.x},${sent.y},${sent.width},${sent.height}` : '', 'x-scale': req.scale !== undefined && req.scale < 1 ? String(req.scale) : '' },
  })
  return new Uint8ClampedArray(out)
}

/** The Layer Style dialog closed: Rust lets go of the pixels it kept for it. */
export const editorStyleForget = () => invoke<void>('editor_style_forget')

/** The Layer Style dialog's built-in patterns. */
export const editorPatterns = () => invoke<{ id: string; name: string }[]>('editor_patterns')

/** A pattern's pixels for its swatch. */
export async function editorPatternRaw(id: string): Promise<ImageData> {
  const buf = await invoke<ArrayBuffer>('editor_pattern_raw', { id })
  const view = new DataView(buf)
  const w = view.getUint32(0, true)
  const h = view.getUint32(4, true)
  return new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h)
}

/** One gradient of the `.grd` preset folder. */
export interface GradientPreset {
  file: string
  index: number
  name: string
  gradient: import('../tools/editor/core/gradient').Gradient
}

/** `folder` null: the folder from settings, else Documents\morytools\Gradients (created). */
export const editorGradientPresets = (folder: string | null = null) =>
  invoke<{ folder: string; presets: GradientPreset[]; broken: string[] }>('editor_gradient_presets', { folder })

export const editorSaveGradient = (name: string, gradient: GradientPreset['gradient'], folder: string | null = null) =>
  invoke<string>('editor_save_gradient', { folder, name, gradient })

export const editorImportGradients = (files: string[], folder: string | null = null) =>
  invoke<number>('editor_import_gradients', { folder, files })

export const editorDeleteGradient = (file: string, index: number) => invoke<void>('editor_delete_gradient', { file, index })

export const editorSaveProject = (path: string, manifest: ProjectManifest, layers: string[], masks?: Array<string | null>) =>
  invoke<void>('editor_save_project', { path, manifest, layers, masks })

export const editorOpenProject = (path: string) => invoke<OpenedProject>('editor_open_project', { path })

export const editorExport = (
  input: string,
  format: 'png' | 'jpg' | 'webp' | 'bmp' | 'tiff',
  quality: number | null = null,
  background: string | null = null,
) => invoke<StagedResult>('editor_export', { input, format, quality, background })

export const editorDecode = (path: string) => invoke<StagedResult>('editor_decode', { path })

export const editorOpenPsd = (jobId: string, path: string) => invoke<OpenedPsd>('editor_open_psd', { jobId, path })

/** PSD or PSB by the extension of `path`; `masks` follow `layers`. Returns what had to be left out. */
export const editorSavePsd = (jobId: string, path: string, manifest: ProjectManifest, layers: string[], masks: Array<string | null>, merged?: string) =>
  invoke<{ skipped: number }>('editor_save_psd', { jobId, path, manifest, layers, masks, merged })

export const editorFonts = () => invoke<string[]>('editor_fonts')
/** The file of an installed font family (null if unknown), to load it as a FontFace. */
export const editorFontFile = (family: string) => invoke<string | null>('editor_font_file', { family })

// ---- font maker ---------------------------------------------------------------

export const fontBuild = (project: FontProject, format: FontFormat) =>
  invoke<StagedResult>('font_build', { project, format })
/** The live line drawn with the project's glyphs, as a staged PNG. */
export const fontRenderPng = (project: FontProject, text: string, params: FontTextPng) =>
  invoke<StagedResult>('font_render_png', { project, text, params })
export const fontInstall = (project: FontProject) => invoke<string>('font_install', { project })
/** Saves to `path`, or to the autosave file when null. */
export const fontProjectSave = (path: string | null, project: FontProject) =>
  invoke<void>('font_project_save', { path, project })
/** Opens `path`, or the autosave (null when there is none). */
export const fontProjectLoad = (path: string | null) => invoke<FontProject | null>('font_project_load', { path })
/** A font file (TTF, OTF, TTC, WOFF) as a new project with the glyphs of `chars`. */
export const fontImport = (path: string, chars: string[]) => invoke<FontProject>('font_import', { path, chars })

// ---- Downloader ---------------------------------------------------------------

export const downloaderStatus = () => invoke<DownloadEngine>('downloader_status')

/** Updates yt-dlp; without `force` only when that is on and the last check is old. */
export const downloaderUpdate = (jobId: string, force: boolean) =>
  invoke<DownloadEngine>('downloader_update', { jobId, force })

export const downloaderProbe = (jobId: string, url: string) => invoke<LinkInfo>('downloader_probe', { jobId, url })

export const downloaderFetch = (jobId: string, url: string, title: string, params: DownloadParams) =>
  invoke<StagedResult>('downloader_fetch', { jobId, url, title, params })

export function onDownloadProgress(cb: (p: DownloadProgress) => void): Promise<UnlistenFn> {
  return listen<DownloadProgress>(EVENTS.downloadProgress, (e) => cb(e.payload))
}
