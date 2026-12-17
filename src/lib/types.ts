import type { ThemeColors } from './theme/colors'
import type { ThemePreset } from './theme/presets'

// Mirrors of the Rust types that cross IPC. Keep in sync with
// crates/mory-core (tool.rs, media.rs, settings.rs, launch.rs, error.rs) and
// src-tauri/src/commands.rs.

export type ToolId =
  | 'compress'
  | 'crop-stretch'
  | 'converter'
  | 'upscale'
  | 'texture-ripper'
  | 'remove-background'
  | 'ico-generator'
  | 'metadata'
  | 'color-picker'
  | 'sprite-sheet'
  | 'pdf-editor'
  | 'editor'
  | 'text-styler'
  | 'repix'
  | 'font-maker'
  | 'downloader'

export type ToolStatus = 'ready' | 'preview' | 'planned'

export interface ToolInfo {
  id: ToolId
  status: ToolStatus
  phase: number
}

export type MediaKind =
  | 'image'
  | 'animated'
  | 'video'
  | 'audio'
  | 'vector'
  | 'pdf'
  | 'document'
  | 'ebook'
  | 'unknown'

export interface FileInfo {
  path: string
  name: string
  ext: string
  kind: MediaKind
  bytes: number
  width: number | null
  height: number | null
  pixelArtHint: boolean
}

export interface StagedResult {
  path: string
  bytes: number
  width: number | null
  height: number | null
}

export type SaveOutcome = { kind: 'saved'; path: string } | { kind: 'exists'; path: string }

export interface LaunchRequest {
  tool: ToolId | null
  action: string | null
  quick: boolean
  files: string[]
}

/** Every command error: `code` picks `error.<code>` in the locale. */
export interface MoryError {
  code: string
  message: string
}

/** A newer morytools (src-tauri/src/updates.rs). */
export interface UpdateInfo {
  version: string
  current: string
  notes: string | null
  size: number | null
  /** Put here by the installer, so it can be updated in place. */
  installed: boolean
}

export type ConflictPolicy = 'add-number' | 'overwrite' | 'ask'

/** `win11_menu::Win11MenuStatus`: the Windows 11 short-menu package (Phase 12). */
export interface Win11MenuStatus {
  supported: boolean
  available: boolean
  installed: boolean
}

/** `mory_mcp::clients::ClientStatus`: an AI agent the built-in MCP server can be written into (D-074). */
export interface McpClientStatus {
  id: string
  name: string
  configPath: string
  installed: boolean
  configured: boolean
  current: boolean
}

/** `quick_window::QuickSnapshot`: an Explorer quick action, for its progress window. */
export interface QuickSnapshot {
  title: string
  total: number
  done: number
  failed: number
  fraction: number
  current: string
  cancelling: boolean
  finished: boolean
  summary: string
}

/** Batch queue lanes (`mory_core::batch::Lane`). */
export type Lane = 'cpu' | 'gpu' | 'model' | 'media' | 'single'

/** `commands::BatchPlan`: each file's lane and every lane's size here. */
export interface BatchPlan {
  lanes: Lane[]
  capacity: Partial<Record<Lane, number>>
}
export type OutputLocation = 'folder' | 'next-to-original'

export interface Settings {
  version: number
  general: { language: string }
  /** Only the Simple design reads `theme`, `colors`, `userThemes` (D-072, src/lib/theme). `theme` '' = unsaved colours. */
  appearance: {
    design: 'foundry' | 'simple'
    theme: string
    colors: ThemeColors
    userThemes: ThemePreset[]
    reducedMotion: boolean
    /** Interface size, percent of the layout's own size; 0 = auto (D-125, src-tauri/src/ui_scale.rs). */
    uiScale: number
  }
  output: {
    location: OutputLocation
    folder: string | null
    nameTemplate: string
    conflict: ConflictPolicy
    openFolderAfterSaveAll: boolean
  }
  privacy: { stripMetadata: boolean; allowNetwork: boolean }
  performance: { gpuIndex: number | null; upscaleTile: number; upscaleModels: string | null; threads: number }
  shell: { contextMenu: boolean; tools: ToolId[]; quickProgress: boolean }
  /** `dismissed`: the version answered "Later"; its window no longer opens by itself. */
  updates: { checkOnStart: boolean; dismissed: string | null }
  /** `gradientFolder` null: Documents\morytools\Gradients. */
  /** Snapping while dragging: to edges and to centre lines (D-071). */
  editor: { gradientFolder: string | null; snapEdges: boolean; snapCenters: boolean; psdUntagged: 'srgb' | 'adobeRgb' }
  downloader: {
    autoUpdate: boolean
    nightly: boolean
    saveWhenDone: boolean
    /** null: the output folder. */
    folder: string | null
    mode: 'video' | 'audio'
    height: number | null
    audioFormat: 'mp3' | 'm4a'
    bitrate: number
    tags: boolean
    h264: boolean
  }
  hotkeys: Record<string, string>
}

export type ResampleFilter = 'lanczos' | 'bicubic' | 'bilinear' | 'nearest'

/** Final size of the cropped area (stretch / scale). */
export interface OutputSize {
  width: number
  height: number
}

export type JpegSubsampling = 's444' | 's422' | 's420'

export interface PngOptions {
  qualityMin: number
  qualityMax: number
  maxColors: number
  dithering: number
  speed: number
  losslessOnly: boolean
  level: number
  zopfli: boolean
}

export interface JpegOptions {
  quality: number
  subsampling: JpegSubsampling
  progressive: boolean
  smoothing: number
}

export interface WebpOptions {
  quality: number
  method: number
  lossless: boolean
  nearLossless: number
  exact: boolean
}

export interface GifOptions {
  colors: number
  dithering: number
  quality: number
}

/** Mirrors `compress::CompressParams`; null formats follow `strength`. */
export interface CompressParams {
  strength: number
  png: PngOptions | null
  jpeg: JpegOptions | null
  webp: WebpOptions | null
  gif: GifOptions | null
  /** Video and audio; mirrors `av::AvOptions`. */
  av: AvOptions
}

export type EncoderPreset = 'fast' | 'balanced' | 'slow'
export type AudioMode = 'auto' | 'copy' | 'encode' | 'remove'

export interface AvOptions {
  /** Fit the whole file into this many MB (MiB); null = by strength. */
  targetMb: number | null
  cpuOnly: boolean
  /** Advanced mode; all optional (the Rust side defaults them). */
  preset?: EncoderPreset
  maxKbps?: number | null
  fps?: number | null
  audio?: AudioMode
  audioKbps?: number | null
  sampleRate?: number | null
  channels?: number | null
}

export interface CompressDefaults {
  png: PngOptions
  jpeg: JpegOptions
  webp: WebpOptions
  gif: GifOptions
}

export interface RipPoint {
  x: number
  y: number
}

/** Mirrors `texture_ripper::Region`. Corners: TL, TR, BR, BL of the result. */
export interface RipRegion {
  corners: [RipPoint, RipPoint, RipPoint, RipPoint]
  /** null = automatic from edge lengths */
  width: number | null
  height: number | null
  /** Clockwise quarter turns, 0–3. */
  rotate: number
  flip: boolean
}

export interface RipParams {
  regions: RipRegion[]
}

// ---- ICO Generator (mirrors `mory_tools::ico_generator`) ----------------------

export type IcoOutput = 'ico' | 'cur' | 'favicon'
export type IcoStorage = 'auto' | 'png'

export interface IcoSizeParams {
  size: number
  filter: ResampleFilter
  /** A picture drawn for this size; null takes the main source. */
  source: string | null
}

export interface IcoParams {
  output: IcoOutput
  sizes: IcoSizeParams[]
  storage: IcoStorage
  /** CUR only: fraction of the side, 0–1. */
  hotspot: { x: number; y: number } | null
}

export interface IcoResult extends StagedResult {
  previews: { size: number; path: string }[]
}

export interface IcoEntry {
  width: number
  height: number
  bitsPerPixel: number
  png: boolean
  hotspot: [number, number] | null
  /** The entry as a staged PNG. */
  path: string
  bytes: number
}

// ---- Converter (mirrors `mory_tools::converter`) ---------------------------------

export type DdsFormat = 'bc1' | 'bc3' | 'bc7' | 'rgba'
export type GifDither = 'sierra' | 'bayer' | 'floyd-steinberg' | 'none'
export type SvgMode = 'embed' | 'trace'

/** A format a file converts into and the packs that takes (`ffmpeg`, `libreoffice`, `mupdf`, `calibre`, `inkscape`, `ghostscript`, `uniconvertor`, `pandoc`). */
export interface ConvertTarget {
  format: string
  packs: string[]
}

export interface FormatGroup {
  format: string
  group: 'image' | 'document' | 'sheet' | 'slides' | 'ebook' | 'vector' | 'video' | 'audio' | 'frames'
}

export interface ConvertParams {
  jpegQuality: number
  /** Under transparency for targets without alpha (JPEG, HDR). */
  background: [number, number, number]
  webpLossless: boolean
  webpQuality: number
  avifQuality: number
  avifSpeed: number
  ddsFormat: DdsFormat
  ddsMipmaps: boolean
  /** SVG input: its own size times this. */
  svgScale: number
  /** 0–100, 100 best, when video has to be encoded. */
  videoQuality: number
  /** Copy streams the target container can hold. */
  remux: boolean
  audioKbps: number
  /** Video → GIF / WebP. */
  animFps: number
  /** 0 = the source's width. */
  animWidth: number
  gifDither: GifDither
  loopForever: boolean
  everyNth: number
  startMs: number | null
  endMs: number | null
  /** A zip of frames plays at this rate. */
  framesFps: number
  cpuOnly: boolean
  /** PDF / XPS pages as pictures. */
  pdfDpi: number
  /** A picture into SVG: embedded or traced into paths. */
  svgMode: SvgMode
}

// ---- Sprite Sheet (mirrors `mory_tools::sprite_sheet`) ---------------------------

export interface SpriteRect {
  x: number
  y: number
  w: number
  h: number
}

export type SliceOutput = 'frames' | 'gif' | 'webp'

export interface SliceParams {
  method: 'grid' | 'auto'
  cellW: number
  cellH: number
  marginX: number
  marginY: number
  spacingX: number
  spacingY: number
  skipEmpty: boolean
  output: SliceOutput
  fps: number
}

export interface SliceResult extends StagedResult {
  frames: number
}

export type PackLayout = 'grid' | 'maxrects'
export type JsonFormat = 'texture-packer' | 'simple'

export interface PackParams {
  layout: PackLayout
  /** Grid only; null makes it roughly square. */
  columns: number | null
  trim: boolean
  padding: number
  extrude: number
  powerOfTwo: boolean
  maxSize: number
  everyNth: number
}

export interface AtlasFrame {
  name: string
  frame: SpriteRect
  trimmed: boolean
  spriteSource: SpriteRect
  sourceW: number
  sourceH: number
}

export interface Atlas {
  width: number
  height: number
  frames: AtlasFrame[]
}

export interface PackResult extends StagedResult {
  atlas: Atlas
}

// ---- Color Picker (mirrors `mory_tools::color_picker`) ----------------------------

export type PaletteMethod = 'kmeans' | 'median-cut'

export interface PaletteParams {
  count: number
  method: PaletteMethod
  ignoreExtremes: boolean
}

export interface PaletteColor {
  rgb: [number, number, number]
  /** Fraction of the counted pixels, 0–1. */
  share: number
}

/** Shades of a picture close to a picked colour (`color_similar`). */
export interface SimilarColors {
  /** Darkest first; `share` is the part of the similar pixels. */
  colors: PaletteColor[]
  /** Part of the picture's opaque pixels that is similar, 0–1. */
  coverage: number
  /** Staged PNG whose alpha is opaque where pixels are not similar. */
  mask: string
}

// ---- Metadata (mirrors `mory_tools::metadata`) ----------------------------------

export type StripMode = 'all' | 'gps' | 'camera' | 'keep-copyright'

export interface StripParams {
  mode: StripMode
}

export interface MetaField {
  name: string
  value: string
  private: boolean
}

export interface MetaGroup {
  /** file, exif, gps, xmp, iptc, icc, text, comment, other, tags */
  id: string
  fields: MetaField[]
}

export interface MetadataReport {
  groups: MetaGroup[]
  position: { lat: number; lon: number } | null
  /** Modes this file supports; video and audio only 'all'. */
  modes: StripMode[]
  width: number | null
  height: number | null
}

/** Mirrors `mory_sidecar::install::Manifest`. */
export interface PackManifest {
  id: string
  version: string
  files: { path: string; sha256: string }[]
  licenses: string[]
  size: number
}

export interface PackInfo {
  id: string
  installed: PackManifest | null
  downloadSize: number | null
  version: string | null
}

export interface UpscaleModel {
  name: string
  scales: number[]
  dir: string
  builtin: boolean
}

export interface UpscaleParams {
  model: string
  /** Times the source; the app offers 1.5–8 in halves. */
  scale: number
  tta: boolean
}

/** Mirrors `remove_bg::brush::Stroke`; source-image pixels. */
export interface NobgStroke {
  keep: boolean
  size: number
  points: [number, number][]
}

/** Mirrors `remove_bg::RemoveBgParams`; the result is always transparent. */
export interface NobgParams {
  decontaminate: boolean
  hardEdges: boolean
  strokes: NobgStroke[]
}

/** Mirrors `commands::MaskResult`. */
export interface NobgMask {
  path: string
  width: number
  height: number
  provider: 'directMl' | 'coreMl' | 'cpu'
  millis: number
}

/** Source pixels, after EXIF orientation. */
export interface CropRect {
  x: number
  y: number
  width: number
  height: number
}

export interface CropStretchParams {
  /** null = no spatial crop */
  crop: CropRect | null
  /** null = keep the crop size; otherwise stretch to this size. */
  output: OutputSize | null
  filter: ResampleFilter
  /** Animated only; null = from the beginning. */
  startMs: number | null
  /** Animated only; null = to the end (exclusive). */
  endMs: number | null
  /** Animated only; 1 = unchanged, 0.25..4. */
  speed: number
  /** Video and audio; mirrors `crop_stretch::TrackParams`. Optional for images. */
  tracks?: TrackParams
}

/** One track's piece and speed; mirrors `crop_stretch::TimeEdit`. */
export interface TimeEdit {
  startMs: number | null
  endMs: number | null
  speed: number
  /** The track cut into pieces; empty / missing = one piece from the fields above. */
  pieces?: Piece[]
}

/** One kept piece of a track in source time; mirrors `crop_stretch::Piece`. */
export interface Piece {
  startMs: number
  endMs: number
  /** 0.25–4. */
  speed: number
  /** Played backwards. */
  reverse: boolean
  /** Sound volume 0–1. */
  volume: number
}

export type LengthFit = 'pad' | 'shortest' | 'stretch'

export interface TrackParams {
  dropVideo: boolean
  dropAudio: boolean
  /** The audio's own trim and speed; null follows the video. */
  audio: TimeEdit | null
  /** Speed changes the pitch, like a record. */
  record: boolean
  fit: LengthFit
  /** The video track (or the only one) cut into pieces; empty = one piece. */
  pieces: Piece[]
}

export interface AnimationInfo {
  frameCount: number
  durationMs: number
  delaysMs: number[]
  width: number
  height: number
}

/** Mirrors `av::MediaInfo` (ffprobe). */
export interface MediaInfo {
  container: string
  durationMs: number
  bytes: number
  bitRate: number | null
  video: VideoStream | null
  audio: AudioStream | null
}

export interface VideoStream {
  codec: string
  /** As shown, after `rotation`. */
  width: number
  height: number
  rotation: number
  fps: number
  pixFmt: string
  bitRate: number | null
}

export interface AudioStream {
  codec: string
  sampleRate: number
  channels: number
  bitRate: number | null
}

export interface JobProgress {
  jobId: string
  fraction: number
}

export const EVENTS = {
  jobProgress: 'job://progress',
  launchRequest: 'launch://request',
  downloadProgress: 'download://progress',
  menuAction: 'menu://action',
} as const

// ---- Text Styler (crates/mory-tools/src/text_styler.rs) ----

export type TextLatin = 'auto' | 'always' | 'never'

/** How several styles share one text: blended inside words, a style per word, or one over another. */
export type TextMixMode = 'blend' | 'words' | 'layers'

export interface TextParams {
  /** 0–100. */
  intensity: number
  seed: number
  latin: TextLatin
}

export interface TextPreset {
  id: string
  group: string
  latin: boolean
  tunable: boolean
  random: boolean
}

export interface TextStyled {
  id: string
  text: string
}

export interface TextImageParams {
  /** Pixels, 8–400. */
  fontSize: number
  color: [number, number, number]
  /** null: transparent. */
  background: [number, number, number] | null
  /** Around the text, as a share of the font size. */
  padding: number
  /** The picture's size; null: as the text needs (one side given: the other by proportion). */
  width: number | null
  height: number | null
}

/** Text Styler › ASCII (crates/mory-tools/src/ascii_art.rs). */
export interface AsciiParams {
  /** Characters across, 8–1000, when `size` is 0. */
  columns: number
  /** The picture's longer side, px: the columns follow from it and `fontSize`. 0: `columns`. */
  size: number
  font: string
  bold: boolean
  /** In any order: their density and shape are measured. */
  chars: string
  /** Leave empty places empty even when `chars` has no space. */
  spaces: boolean
  /** text: `text` is written over the picture, one character per inked cell.
   *  brightness: by density alone; the app no longer offers it (D-113). */
  match: 'brightness' | 'shape' | 'braille' | 'text'
  /** −100–100. */
  brightness: number
  contrast: number
  invert: boolean
  dither: boolean
  /** 0–100. */
  edges: number
  /** Pixels, 4–96. */
  fontSize: number
  lineHeight: number
  /** In font sizes, as is `margin`. */
  letterSpacing: number
  margin: number
  colorBy: 'one' | 'picture'
  color: [number, number, number]
  /** null: transparent. */
  background: [number, number, number] | null
  /** What match `text` writes. */
  text: string
  /** 0–100: how far the picture's own background, grown in from its edges, is left empty. 0: kept. */
  cutout: number
}

export interface AsciiResult {
  path: string
  text: string
  columns: number
  rows: number
  width: number
  height: number
  /** May be smaller than asked when the picture would be too large. */
  fontSize: number
}

export interface AsciiFont {
  family: string
  mono: boolean
}

// ---- PDF Editor (crates/mory-tools/src/pdf_editor) ----------------------------

/** A page as shown: points after its rotation. */
export interface PdfPage {
  width: number
  height: number
  rotation: number
}

export interface PdfInfo {
  pages: PdfPage[]
  needsPassword: boolean
  /** MuPDF had to rebuild a broken structure to open it. */
  repaired?: boolean
  /** A password or restrictions. */
  encrypted?: boolean
  /** Some text on the first pages; scans and pictures have none. */
  hasText?: boolean
}

export type PdfPageSource =
  | { kind: 'page'; path: string; index: number; rotate: number }
  | { kind: 'blank'; width: number; height: number }
  /** A picture as a page of its own shape (WebP, HEIC… are converted first). */
  | { kind: 'image'; path: string }

export type PdfSplitMode = 'ranges' | 'every' | 'each'
export type PdfCompressLevel = 'low' | 'recommended' | 'extreme'
export type PdfFont = 'sans' | 'serif' | 'mono' | 'script'
export type PdfAnchor = 'left' | 'center' | 'right'
export type PdfPosition =
  | 'topLeft'
  | 'top'
  | 'topRight'
  | 'left'
  | 'center'
  | 'right'
  | 'bottomLeft'
  | 'bottom'
  | 'bottomRight'
export type Rgb = [number, number, number]

/** Drawn onto a page; x / y in points from the page's top-left as shown. */
export type PdfMark =
  | { kind: 'text'; page: number; x: number; y: number; size: number; text: string; font: PdfFont; anchor: PdfAnchor; color: Rgb; opacity: number; rotation: number }
  | { kind: 'image'; page: number; x: number; y: number; width: number; height: number; path: string; opacity: number; rotation: number }
  | { kind: 'rect' | 'ellipse'; page: number; x: number; y: number; width: number; height: number; stroke: Rgb | null; fill: Rgb | null; lineWidth: number; opacity: number; rotation: number }
  | { kind: 'line'; page: number; x1: number; y1: number; x2: number; y2: number; color: Rgb; lineWidth: number; opacity: number }
  | { kind: 'ink'; page: number; strokes: [number, number][][]; color: Rgb; lineWidth: number; opacity: number }

export interface PdfArea {
  page: number
  x: number
  y: number
  width: number
  height: number
}

export interface PdfPageRange {
  from: number
  to: number | null
}

export interface PdfNumberParams {
  position: PdfPosition
  margin: number
  template: string
  size: number
  color: Rgb
  font: PdfFont
  start: number
  range: PdfPageRange
}

export interface PdfWatermarkParams {
  text: string
  image: string | null
  size: number
  scale: number
  color: Rgb
  font: PdfFont
  opacity: number
  rotation: number
  position: PdfPosition
  tile: boolean
  range: PdfPageRange
}

export type PdfOp =
  | { op: 'assemble'; pages: PdfPageSource[] }
  | { op: 'split'; input: string; mode: PdfSplitMode; ranges: string; every: number }
  | { op: 'compress'; input: string; level: PdfCompressLevel }
  | { op: 'repair'; input: string }
  | { op: 'pdfA'; input: string }
  | { op: 'protect'; input: string; userPassword: string; ownerPassword: string; allowPrint: boolean; allowCopy: boolean; allowEdit: boolean }
  | { op: 'unlock'; input: string; password: string }
  | { op: 'ocr'; input: string; languages: string[] }
  | { op: 'crop'; input: string; pages: number[]; rect: [number, number, number, number] }
  | { op: 'pageNumbers'; input: string; params: PdfNumberParams }
  | { op: 'watermark'; input: string; params: PdfWatermarkParams }
  | { op: 'stamp'; input: string; marks: PdfMark[] }
  | { op: 'redact'; input: string; areas: PdfArea[] }

export interface PdfStaged {
  path: string
  bytes: number
  /** Empty for Split's zip and for a locked (Protect) result. */
  pages: PdfPage[]
  parts: number
}

export interface PdfTextLine {
  text: string
  x: number
  y: number
  width: number
  height: number
}

export interface PdfChange {
  page: number
  line: PdfTextLine
}

export interface PdfComparison {
  removed: PdfChange[]
  added: PdfChange[]
  pagesA: PdfPage[]
  pagesB: PdfPage[]
}

export interface OcrLanguage {
  code: string
  installed: boolean
}

// ---- Repix (mirrors `mory_tools::repix`) ------------------------------------------

/** Mirrors `repix::RepixParams`. */
export interface RepixParams {
  size: number
  removeBg: boolean
  threshold: number
  limitColors: boolean
  colors: number
  dither: boolean
}

/** Mirrors `commands::RepixResult`: the sprite before hand edits. */
export interface RepixResult {
  path: string
  width: number
  height: number
  bytes: number
  palette: [number, number, number][]
}

/** Inclusive `[x0, y0, x1, y1]`. */
export type RepixRect = [number, number, number, number]

/** Mirrors `repix::Edit`. */
export type RepixEdit =
  | { kind: 'pixels'; color: [number, number, number] | null; pixels: [number, number][] }
  | {
      kind: 'fill'
      x: number
      y: number
      color: [number, number, number]
      tolerance: number
      global: boolean
      selection: RepixRect | null
    }
  | { kind: 'clear'; rect: RepixRect }

// ---- Editor (mirrors mory_tools::editor) --------------------------------------

export type EditorFilter =
  | { kind: 'gaussianBlur'; radius: number }
  | { kind: 'motionBlur'; angle: number; distance: number }
  | { kind: 'pixelate'; cell: number }
  | { kind: 'twirl'; angle: number; radius: number }
  | { kind: 'spherize'; amount: number; radius: number }
  | { kind: 'sharpen'; amount: number; radius: number }
  | { kind: 'addNoise'; amount: number; mono: boolean; seed: number }
  | { kind: 'brightnessContrast'; brightness: number; contrast: number }
  | { kind: 'hueSaturation'; hue: number; saturation: number; lightness: number }
  | { kind: 'invert' }
  | { kind: 'desaturate' }
  | { kind: 'posterize'; levels: number }
  | { kind: 'threshold'; level: number }
  | { kind: 'crystallize'; cell: number }
  | { kind: 'mezzotint'; amount: number }
  | { kind: 'pointillize'; cell: number }
  | { kind: 'fragment'; distance: number }
  /** angle: degrees the wind blows towards, 0 = right, 90 = down. */
  | { kind: 'wind'; strength: number; angle?: number; frequency?: number }
  | { kind: 'findEdges' }
  /** 0 normal, 1 darken only, 2 lighten only. */
  | { kind: 'diffuse'; mode: number }
  /** fill: 0 background, 1 foreground, 2 inverse, 3 original; colours from the swatches. */
  | { kind: 'tiles'; count: number; offset: number; fill: number; foreground?: number[]; background?: number[] }
  | { kind: 'solarize' }
  | { kind: 'emboss'; angle: number; height: number; amount: number }

export interface ProjectLayer {
  name: string
  visible: boolean
  opacity: number
  blend: string
  x: number
  y: number
  locked: boolean
  file: string
  kind?: 'raster' | 'group' | 'fill' | 'modifier' | 'effect' | string
  params?: Record<string, unknown>
  children?: ProjectLayer[]
  mask?: string | null
}

/** `mory_tools::editor::psd_color::ColorSpace`: a document's space when it is not sRGB. */
export interface ColorSpace {
  name: string
  icc: number[]
  /** Per channel, 256 entries: the value as the sRGB coding of the same light. */
  tables: number[][]
  /** Linear document RGB to linear sRGB, row major. */
  matrix: number[]
}

export interface ProjectManifest {
  version: number
  width: number
  height: number
  /** Bottom layer first. */
  layers: ProjectLayer[]
  /** Not sRGB: the view and raster exports go through it. */
  color?: ColorSpace | null
  /** Layer styles' global light (D-093). */
  light?: { angle: number; altitude: number }
}

export interface OpenedProject {
  manifest: ProjectManifest
  layers: string[]
}

/** Mirror of mory_tools::editor::psd::PsdNotes. */
export interface PsdNotes {
  /** Layers without pixels and unknown blend modes (shown as Normal). */
  skipped: number
  /** Pass-through groups whose layers went up a level. */
  flattenedGroups: number
  /** Indexed, bitmap or multichannel PSD: only its merged image was read. */
  usedComposite: boolean
  /** Layer effects (overlays, stroke, shadows, glows) baked into pixels. */
  effectsBaked: number
  /** What the editor cannot show, by Photoshop's names (Curves, Levels, …). */
  unsupported: string[]
}

export interface OpenedPsd {
  manifest: ProjectManifest
  layers: string[]
  notes: PsdNotes
}

// ---- Font Maker (crates/mory-tools/src/font_maker/mod.rs) --------------------

export type FontMode = 'vector' | 'pixel'
export type FontFormat = 'ttf'

export interface FontMetrics {
  ascender: number
  descender: number
  capHeight: number
  xHeight: number
}

export interface FontSpacing {
  left: number
  right: number
  space: number
}

/** Font units: 1000 per em, y up. */
export interface FontStroke {
  /** The brush's chain of discs `[x, y, radius]`, joined by their hulls (2.9.8, again since 3.4.0). */
  points: [number, number, number][]
  /** A closed outline, filled non-zero: an imported font's glyph, or a brush stroke of 2.9.9–3.3.9. */
  outline: [number, number][]
  erase: boolean
}

/** Live line as PNG (font_maker::render::TextPng). */
export interface FontTextPng {
  size: number
  color: [number, number, number]
  background: [number, number, number] | null
  padding: number
}

export interface FontGlyph {
  strokes: FontStroke[]
  /** Pixel mode: filled cells `[column, row]`. */
  cells: [number, number][]
  left: number | null
  right: number | null
}

export interface FontProject {
  version: number
  name: string
  mode: FontMode
  metrics: FontMetrics
  grid: number
  spacing: FontSpacing
  /** One character → its drawing. */
  glyphs: Record<string, FontGlyph>
}

// ---- Downloader (crates/mory-tools/src/downloader.rs, src-tauri/src/downloader.rs) ----

export interface DownloadParams {
  mode: 'video' | 'audio'
  /** Largest size, the smaller side in pixels; null is the best there is. */
  height: number | null
  audioFormat: 'mp3' | 'm4a'
  /** MP3 bit rate, kbps. */
  bitrate: number
  tags: boolean
  /** A picture that is not H.264 becomes H.264. */
  h264: boolean
}

export interface DownloadQuality {
  height: number
  fps: number
  bytes: number | null
  /** H.264, which every player opens. */
  h264: boolean
}

/** What a link points at. */
export interface LinkInfo {
  url: string
  title: string
  uploader: string | null
  durationMs: number | null
  /** Best first. */
  qualities: DownloadQuality[]
  audioBytes: number | null
  /** A file, when the site gave a cover. */
  cover: string | null
}

export interface DownloadProgress {
  jobId: string
  stage: 'download' | 'process'
  fraction: number | null
  /** Bytes per second. */
  speed: number | null
  /** Seconds. */
  eta: number | null
}

export interface DownloadEngine {
  version: string | null
  /** Seconds since 1970. */
  lastCheck: number | null
  updated: boolean
}
