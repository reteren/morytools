<!--
  Editor (docs/tools/editor.md, Phase 14): a light Photoshop.

    menus + tool options (top) · tools (left) · the canvas (center) · colors, layers (right)

  The document lives in the webview as layer canvases (core/doc.svelte.ts):
  painting, selections, fills and the layer stack run here; filters run in
  Rust on a PNG of the layer (editor_filter). Save sends one composite PNG
  to Rust (editor_put_png, D-057) and goes through the usual save flow.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog'
  import { confirm, confirmState } from '../../lib/stores/confirm.svelte'

  import ColorField from '../../lib/components/ColorField.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import AngleDial from '../../lib/components/AngleDial.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import Icon from '../../lib/components/Icon.svelte'
  import SawSpinner from '../../lib/components/SawSpinner.svelte'
  import TabStrip from '../../lib/components/TabStrip.svelte'
  import { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { IS_MAC, isEditable, shortcutKey, modKey, keyLabel } from '../../lib/keys'
  import { pinch } from '../../lib/pinch'
  import { rustStyle, seedOf } from '../../lib/rust'
  import { floating } from '../../lib/floating'
  import { rustField, rustFieldIf } from '../../lib/rustField'
  import { app, onCloseTool, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { EditorFilter, FileInfo, ProjectLayer, ProjectManifest } from '../../lib/types'
  import { Stroke, DEFAULT_BRUSH, type BrushOptions, type StrokeKind } from './core/brush'
  import { BLENDS, ctx2d, EditorDoc, Layer, newCanvas, type Blend, type PixelSnapshot } from './core/doc.svelte'
  import { floodFill, gradientFill } from './core/fill'
  import { GRADIENT_PRESETS, type GradientValue } from './core/gradient'
  import { FILTERS, buildFilter, rememberValues, startValues, type FilterDef } from './core/filters'
  import {
    combine,
    createMask,
    ellipseMask,
    featherMask,
    growMask,
    invertMask,
    isEmpty,
    magicWand,
    maskBounds,
    polygonMask,
    rectMask,
    selectAll,
    shrinkMask,
    type CombineMode,
    type Mask,
    type Rect,
  } from './core/mask'
  import * as ops from './core/ops'
  import { deleteColor } from './core/deletecolor'
  import { ColorReplacer } from './core/replacecolor'
  import { EXACT_COLORS, Recolorer, type RecolorGroup, type RecolorTarget } from './core/recolor'
  import { MagneticLasso } from './core/magnetic'
  import { QuickAnalysis, QuickSelect } from './core/quickselect'
  import { AUTO_ENHANCE, refineMask, SOFT_EDGE } from './core/refine'
  import { opaqueBounds, snapLines, snapMove, SNAP_PX, targetsFrom, type SnapKinds, type SnapTargets } from './core/snap'
  import { maskOutline } from './core/outline'
  import { Renderer, type View } from './core/render'
  import { isEffectKind, type EffectRunner, type Runners, type StyleRunner } from './core/composite'
  import { clearScratch, compositeComplete } from './core/composite'
  import { deleteColorInto, filterInto, gpuKind } from './core/gpufilters'
  import { liquifyDab } from './core/liquify'
  import { blurDab, burnDab, cloneDab, createSmudge, dodgeDab, sharpenDab, smudgeDab, spongeDab, type SmudgeState, type SpongeMode, type ToneRange } from './core/retouch'
  import { apply as applyAffine, cornerAngle, cornerIndex, corners, distanceToBox, drag as dragTransform, fromBox, handlePoints, hitHandle, project, resizeCursor, squareToQuad, transformedBounds, type Affine, type Handle, type Quad, type TransformState } from './core/transform'
  import { drawWarped, warpCanvas } from './core/distort'
  import { toSrgb } from './core/colorspace'
  import { dropPicture, loadPicture, pictureSize, type Picture } from './core/picture'
  import { contentBounds, flipLayer, rotateLayer, scaleLayer, unionRects } from './core/layerxform'
  import { boxQuad, docQuadOf, instances, isParallelogram, makeContents, placedLayer, quadAffine, type SmartContents } from './core/smart'
  import { carryProps, paintText, renderText, textBox, textLayer } from './core/text'
  import { barShift, docAffine, insideText, linearCss, readTextPlacement, sameAffine, textParams, type TextAlign, type TextData } from './core/textplace'
  import { ensureFont } from './core/fontload'
  import FontPicker from './FontPicker.svelte'
  import LayersPanel from './LayersPanel.svelte'
  import LayerStylePanel from './LayerStylePanel.svelte'
  import { cloneStyle, emptyStyle, FULL_RANGE, readStyle, styleActive, type GlobalLight, type LayerStyle } from './core/layerstyle'
  import GradientEditor from './GradientEditor.svelte'
  import RecolorGroups from './RecolorGroups.svelte'
  import CameraRawPanel from './CameraRawPanel.svelte'
  import { RAW_ALL_OFF, RAW_OFF_KEY, rawAvailable, rawDefaults, RawDeveloper, rawEditing, rawEffective, rawEffectiveCurves, rawHistogramCopy, rawHistogramRead, rawIsIdentity, rawOffMask, rawOffSet, rawRelease, setRawListener, type RawSectionId, type RawValues } from './core/cameraraw'
  import { curveParams, curvesFrom, linearCurves, type CurveId, type CurvePoints, type RawCurves } from './core/rawcurve'

  type Tool =
    | 'move'
    | 'crop'
    | 'marquee'
    | 'ellipse'
    | 'lasso'
    | 'polygon'
    | 'magnetic'
    | 'wand'
    | 'quickSelect'
    | 'brush'
    | 'pencil'
    | 'eraser'
    | 'magicEraser'
    | 'smudge'
    | 'blurBrush'
    | 'sharpen'
    | 'twirl'
    | 'bloat'
    | 'clone'
    | 'dodge'
    | 'bucket'
    | 'gradient'
    | 'eyedropper'
    | 'text'
    | 'shape'
    | 'hand'
    | 'zoom'
  type Rgb = [number, number, number]
  type ShapeKind = 'rect' | 'triangle' | 'ellipse' | 'line' | 'hexagon'
  type Dialog = 'new' | 'imageSize' | 'canvasSize' | 'filter' | 'fill' | 'gradient' | 'feather' | 'grow' | 'shrink' | 'deleteColor' | 'replaceColor' | 'recolor' | 'semiAlpha' | 'layerStyle' | null

  // Icons: 24×24 stroked paths (placeholder art, the author draws the skin).
  /** The author's color picker icon (16×16 original, scaled to the 24 grid). */
  const EYEDROPPER = 'M15.9 3.6a2.85 2.85 0 0 1 4.05 4.05l-2.25 2.25.9.9-1.5 1.5-.9-.9-7.5 7.5H5.85v-2.85l7.5-7.5-.9-.9 1.5-1.5.9.9z'
  /** A step not made by a tool (a menu command, a layer change). */
  const HISTORY_STEP_ICON = 'M5 4h10l4 4v12H5zM15 4v4h4M8 12h8M8 16h6'
  /** » folds the History column to the right, « opens it again. */
  /** The same icon as the pointer while picking: white on a dark edge, hot spot at the tip. */
  const PICK_CURSOR = `url("data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke-linejoin='round'><path d='${EYEDROPPER}' stroke='#000' stroke-width='3.4'/><path d='${EYEDROPPER}' stroke='#fff' stroke-width='1.6'/></svg>`,
  )}") 6 19, crosshair`
  /** A picture, for the tabs of the open documents. */
  const ICON_PICTURE = 'M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4M15.5 9h.01'

  const ICON = {
    move: 'M12 2v20M2 12h20M12 2l-3 3M12 2l3 3M12 22l-3-3M12 22l3-3M2 12l3-3M2 12l3 3M22 12l-3-3M22 12l-3 3',
    crop: 'M6 2v14a2 2 0 0 0 2 2h14M18 22V8a2 2 0 0 0-2-2H2',
    marquee: 'M4 4h3M10 4h4M17 4h3v3M20 10v4M20 17v3h-3M14 20h-4M7 20H4v-3M4 14v-4M4 7V4',
    ellipse: 'M12 4a8 8 0 0 1 8 8M20 12a8 8 0 0 1-8 8M12 20a8 8 0 0 1-8-8M4 12a8 8 0 0 1 8-8',
    lasso: 'M7 18c-3-1-4-4-3-7 2-5 10-7 14-4 3 2 2 6-2 7-3 1-7 1-9 0M7 18c0 2 1 3 3 3',
    polygon: 'M4 18L8 5l7 4 5-3-2 13z',
    magnetic: 'M7 17c-3-1-4-4-3-7 2-5 10-7 14-4M7 17c0 2 1 3 3 3M15 12v5a3 3 0 0 0 6 0v-5M15 14h2M19 14h2',
    wand: 'M4 20L15 9M17 3v3M20 6h-3M21 10l-2-1M13 4l1 2M15 9l2 2',
    quickSelect: 'M5 19c2-6 4-9 8-11M13 8c2-1 4-1 5 1M3 12a6 6 0 0 1 6-6M17 14l1.5 3 3 .5-2.2 2 .5 3-2.8-1.5-2.8 1.5.5-3-2.2-2 3-.5z',
    brush: 'M9.5 14.5L19 5a1.4 1.4 0 0 1 2 2l-9.5 9.5M9.5 14.5c-2 0-4 1-4 3.5 0 1.5-1 2-2.5 2 2 1.5 7 1 8-1.5.5-1.4 0-3-1.5-4z',
    pencil: 'M4 20l1-5L16 4l4 4L9 19zM14 6l4 4',
    eraser: 'M8 20h12M5 15l9-9 6 6-8 8H8zM9 11l6 6',
    magicEraser: 'M8 20h12M5 15l7-7 6 6-6 6H8zM9 11l5 5M17 2v3M20 5h-3M21 9l-2-1',
    smudge: 'M9 21c-2 0-3-1-3-3v-6a2 2 0 0 1 4 0V4a2 2 0 0 1 4 0v8l3-2a2 2 0 0 1 2 3l-4 6c-1 2-3 3-6 3z',
    blurBrush: 'M12 3c3 4 6 7.5 6 11a6 6 0 0 1-12 0c0-3.5 3-7 6-11z',
    sharpen: 'M12 3l6 13a6 6 0 0 1-12 0z',
    twirl: 'M12 12a1.5 1.5 0 1 1 1.5-1.5M13.5 10.5a3.5 3.5 0 1 1-4.5-3.3M9 7.2a6 6 0 1 1-5 6.3M4 13.5a8.5 8.5 0 0 0 16.5 1',
    bloat: 'M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 9v6M9 12h6M6.5 8.5l2 2M17.5 8.5l-2 2M6.5 15.5l2-2M17.5 15.5l-2-2',
    clone: 'M9 14h6l1 3H8zM10 14V9a2 2 0 1 1 4 0v5M5 21h14M7 17h10v4H7z',
    dodge: 'M12 3a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM12 15v6M9 21h6',
    bucket: 'M5 11l7-7 8 8-7 7zM5 11h15M20 16c0 2 1 3 1 4a1 1 0 0 1-2 0c0-1 1-2 1-4z',
    gradient: 'M3 5h18v14H3zM7 5v14M11 5v14',
    text: 'M5 6V4h14v2M12 4v16M9 20h6',
    hand: 'M8 13V5a1.5 1.5 0 0 1 3 0v6M11 11V4a1.5 1.5 0 0 1 3 0v7M14 11V5a1.5 1.5 0 0 1 3 0v8M17 12a1.5 1.5 0 0 1 3 0v3a7 7 0 0 1-7 7h-1a7 7 0 0 1-6-3l-3-5a1.5 1.5 0 0 1 2.5-1.5L8 15',
    zoom: 'M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM21 21l-6-6M7 10h6M10 7v6',
    rect: 'M4 5h16v14H4z',
    triangle: 'M12 4l9 16H3z',
    circle: 'M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16z',
    line: 'M4 20L20 4',
    hexagon: 'M7.5 4h9l4.5 8-4.5 8h-9L3 12z',
  }
  /** Every tool with its own shortcut and icon (also names History steps). */
  const TOOLS: { id: Tool; key: string; icon: string }[] = [
    { id: 'move', key: 'V', icon: ICON.move },
    { id: 'marquee', key: 'M', icon: ICON.marquee },
    { id: 'ellipse', key: 'M', icon: ICON.ellipse },
    { id: 'lasso', key: 'L', icon: ICON.lasso },
    { id: 'polygon', key: 'L', icon: ICON.polygon },
    { id: 'magnetic', key: 'L', icon: ICON.magnetic },
    { id: 'wand', key: 'W', icon: ICON.wand },
    { id: 'quickSelect', key: 'W', icon: ICON.quickSelect },
    { id: 'crop', key: 'C', icon: ICON.crop },
    { id: 'brush', key: 'B', icon: ICON.brush },
    { id: 'pencil', key: 'B', icon: ICON.pencil },
    { id: 'eraser', key: 'E', icon: ICON.eraser },
    { id: 'magicEraser', key: 'E', icon: ICON.magicEraser },
    { id: 'bucket', key: 'G', icon: ICON.bucket },
    { id: 'gradient', key: 'Shift+G', icon: ICON.gradient },
    { id: 'blurBrush', key: 'R', icon: ICON.blurBrush },
    { id: 'smudge', key: 'R', icon: ICON.smudge },
    { id: 'sharpen', key: 'R', icon: ICON.sharpen },
    { id: 'twirl', key: 'J', icon: ICON.twirl },
    { id: 'bloat', key: 'J', icon: ICON.bloat },
    { id: 'text', key: 'T', icon: ICON.text },
    { id: 'shape', key: 'U', icon: ICON.rect },
    { id: 'zoom', key: 'Z', icon: ICON.zoom },
    // Not on the palette (author's list, 2026-11-05), still on their keys.
    { id: 'eyedropper', key: 'I', icon: EYEDROPPER },
    { id: 'clone', key: 'S', icon: ICON.clone },
    { id: 'dodge', key: 'O', icon: ICON.dodge },
    { id: 'hand', key: 'H', icon: ICON.hand },
  ]
  /** One entry of a palette slot: a tool, for shapes also which shape. */
  interface PaletteItem {
    key: string
    tool: Tool
    shape?: ShapeKind
    icon: string
    label: string
  }
  const item = (tool: Tool, label = `editor.tool.${tool}`): PaletteItem => ({ key: tool, tool, icon: TOOLS.find((x) => x.id === tool)!.icon, label })
  const shapeItem = (shape: ShapeKind, icon: string): PaletteItem => ({ key: `shape:${shape}`, tool: 'shape', shape, icon, label: `editor.shape.${shape}` })
  /**
   * The tool palette as the author laid it out (2026-11-05), Photoshop style:
   * one slot per group showing its last used tool; a corner mark means more
   * tools behind it (right-click or hold to open them). The group's letter
   * picks the slot, Shift+letter steps through the group.
   */
  const PALETTE: { letter: string; items: PaletteItem[]; start?: number }[] = [
    { letter: 'V', items: [item('move')] },
    { letter: 'M', items: [item('marquee'), item('ellipse')] },
    { letter: 'L', items: [item('lasso'), item('polygon'), item('magnetic')] },
    { letter: 'W', items: [item('wand'), item('quickSelect')] },
    { letter: 'C', items: [item('crop')] },
    { letter: 'B', items: [item('brush'), item('pencil')] },
    { letter: 'E', items: [item('eraser'), item('magicEraser')] },
    { letter: 'G', items: [item('bucket')] },
    { letter: 'Shift+G', items: [item('gradient')] },
    { letter: 'R', items: [item('blurBrush'), item('smudge'), item('sharpen')], start: 1 },
    // Liquify, between the finger and Text (2.6.8, author).
    { letter: 'J', items: [item('twirl'), item('bloat')] },
    { letter: 'T', items: [item('text')] },
    { letter: 'U', items: [shapeItem('rect', ICON.rect), shapeItem('triangle', ICON.triangle), shapeItem('ellipse', ICON.circle), shapeItem('line', ICON.line), shapeItem('hexagon', ICON.hexagon)] },
    { letter: 'Z', items: [item('zoom')] },
  ]
  const ALIGN_ICONS = { left: 'M4 6h16M4 10h10M4 14h16M4 18h10', center: 'M4 6h16M7 10h10M4 14h16M7 18h10', right: 'M4 6h16M10 10h10M4 14h16M10 18h10' }
  const FONTS = ['Segoe UI', 'Arial', 'Tahoma', 'Verdana', 'Georgia', 'Times New Roman', 'Courier New', 'Consolas', 'Impact', 'Comic Sans MS']
  /** Formats the webview decodes itself; the rest goes through Rust (editor_decode). */
  const WEB_DECODES = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg'])
  const SAVE_FORMATS = ['png', 'jpg', 'webp', 'bmp', 'tiff'] as const
  const PROJECT_EXT = 'mtproj'
  const HISTORY_LIMIT = 40
  /** The wheel scrolls and zooms this many times slower than its raw step. */
  const WHEEL_DAMPING = 2.5

  // ---- state --------------------------------------------------------------------

  let doc = $state<EditorDoc | null>(null)
  let history = $state.raw(new History(HISTORY_LIMIT))
  /** Bumped after every undoable step so the buttons re-check canUndo. */
  let steps = $state(0)

  let tool = $state<Tool>('brush')
  let primary = $state<Rgb>([0, 0, 0])
  let secondary = $state<Rgb>([255, 255, 255])
  let editing = $state<'primary' | 'secondary'>('primary')

  let brush = $state<BrushOptions>({ ...DEFAULT_BRUSH })
  let pencil = $state<BrushOptions>({ ...DEFAULT_BRUSH, size: 1, hardness: 1 })
  let eraser = $state<BrushOptions>({ ...DEFAULT_BRUSH, size: 40, hardness: 0.6 })
  let retouch = $state({ size: 60, hardness: 0.5, strength: 0.5, frequency: 1 })
  /** Liquify (Twirl, Fisheye): only a size and a strength, Inverse per tool (2.6.8, author). */
  let liquify = $state({ size: 150, strength: 0.5, twirlInverse: false, bloatInverse: false })
  let toneMode = $state<'dodge' | 'burn' | 'sponge'>('dodge')
  let toneRange = $state<ToneRange>('midtones')
  let spongeMode = $state<SpongeMode>('desaturate')
  /** Clone stamp: where Alt+click took the source, and the offset of the current alignment. */
  let cloneSource = $state<{ x: number; y: number } | null>(null)
  let cloneOffset: { x: number; y: number } | null = null
  /** Free transform (Ctrl+T) of the active layer or of the selected pixels. */
  let xform = $state.raw<{
    layer: Layer
    gradient: boolean
    gradientBase: GradientValue | null
    /** Pixels being transformed; pixel (0, 0) sits at state.box.x/y. */
    source: HTMLCanvasElement
    /** Selection clip when pixels were lifted out of the layer (the hole they leave). */
    clip: HTMLCanvasElement | null
    state: TransformState
  } | null>(null)
  /**
   * An open document (D-104): a tab in the strip beside the menus. What
   * belongs to the one on screen is in the variables above and below; a
   * document behind it keeps its own in `parked`.
   */
  interface DocTab {
    id: number
    root: EditorDoc
    /** The file it was opened from or last saved to: the tab's tooltip. */
    path: string | null
    parked: Session
    /** The contents of a smart object (D-108): the tab they were opened from, and what is open here. */
    smart?: { parent: number; contents: SmartContents }
  }
  interface Session {
    doc: EditorDoc
    history: History
    /** Null: not shown yet, fitted when it is. */
    view: View | null
    layeredPath: string | null
    cloneSource: { x: number; y: number } | null
    cloneOffset: { x: number; y: number } | null
  }
  let tabs = $state.raw<DocTab[]>([])
  let tabId = $state<number | null>(null)
  let lastTabId = 0
  let tabStrip: HTMLDivElement | undefined = $state()
  /** Steps inside one free transform: Ctrl+Z / Ctrl+Y walk them before it is applied. */
  let xformUndo: TransformState[] = []
  let xformRedo: TransformState[] = []
  /** Crop tool: the frame waiting for Enter (the whole picture when the tool is taken). */
  let cropRect = $state<Rect | null>(null)
  /** Ctrl was held on the last drag of a frame edge: the picture is stretched into the frame, not cut. */
  let cropStretch = $state(false)
  /** Resize cursor over a frame edge or corner. */
  let cropCursor = $state<string | null>(null)
  /** Where Enter in the Crop tool goes back to. */
  let toolBeforeCrop: Tool = 'move'
  type CropEdges = { l: boolean; r: boolean; t: boolean; b: boolean }
  let selMode = $state<CombineMode>('replace')
  let selAntialias = $state(true)
  let wandTolerance = $state(32)
  let wandContiguous = $state(true)
  let wandAllLayers = $state(false)
  let magicEraserOpacity = $state(100)
  /** Quick Selection's Auto-Enhance (core/refine.ts): the edge flows onto the picture's edges. */
  let quickEnhance = $state(true)
  let bucketTolerance = $state(32)
  let bucketContiguous = $state(true)
  let fillOpacity = $state(1)
  let gradientType = $state<'linear' | 'radial'>('linear')
  // On by default (2.6.8, author).
  let gradientToTransparent = $state(true)
  /** The gradient window is one rusted sheet, rust thickest round every
   *  control as round Cancel / Apply, no clean steel and no plate inside
   *  the plate (2.6.8, author). */
  const GRADIENT_RUST = {
    seed: 5401,
    targets: '.btn, .field, .well, .bar, .swatch, .dial, .trigger, input[type=range], input[type=checkbox], .marker',
    clean: '.label, .stamp, .key',
    edges: [1, 1, 1, 1] as [number, number, number, number],
    edgeReach: 18,
    reach: 22,
    halo: 1.3,
    soft: 0.8,
    stains: 1.7,
    floor: 0.42,
    drips: 0.07,
    blend: true,
    // Rust melts into the iron over a few texels instead of ending at an
    // edge (2.7.5, author: "it goes into the iron too sharply").
    smooth: 3,
  }
  let textSize = $state(48)
  let textFont = $state('Segoe UI')
  let textAlign = $state<TextAlign>('left')
  /** Installed font families (editor_fonts); the short list until they arrive. */
  let fonts = $state<string[]>(FONTS)
  /** The font under the pointer in a font list: shown on the text until the pointer leaves. */
  let fontPreview = $state<string | null>(null)
  // A font installed while morytools runs is unknown to WebView2: load it
  // from its file as soon as it is picked, previewed or edited.
  $effect(() => {
    const face = fontPreview ?? textEdit?.font
    if (face) void ensureFont(face)
  })
  /** The colour picker of the text box is open. */
  let textColorOpen = $state(false)
  let shapeKind = $state<ShapeKind>('rect')
  let shapeFill = $state(true)
  let shapeStroke = $state(4)

  let view = $state<View>({ zoom: 1, panX: 0, panY: 0 })
  /** Size of the canvas area, CSS pixels. */
  let viewW = $state(0)
  let viewH = $state(0)

  // A short window (2.9.2, author: the last keys and the colour plates went
  // under the bottom edge). The spaces between the tool keys shrink (down to
  // none) until the colour plates fit; the colour square gives up height
  // (down to 110 px) so the layers keep LAYERS_MIN_H of the right panel.
  const LAYERS_MIN_H = 300
  let toolsH = $state(0)
  // The keys and the plates are 36 px each; at full size the spaces are the
  // 8 px padding at both ends, 5 px between keys and 10 px above the plates.
  const keySpace = $derived.by(() => {
    if (!toolsH) return 1
    const room = toolsH - (PALETTE.length + 1) * 36
    return Math.max(0, Math.min(1, room / (16 + (PALETTE.length - 1) * 5 + 10)))
  })
  /** Room left under the keys for the column's foot (a vent and hazard tape), px. */
  const footRoom = $derived(toolsH ? toolsH - (PALETTE.length + 1) * 36 - (16 + (PALETTE.length - 1) * 5 + 10) : 0)
  let sideH = $state(0)
  let colorH = $state(0)
  let squareH = $state(300)
  $effect(() => {
    if (!sideH || !colorH) return
    // The colour field's parts under the square, measured.
    const rest = colorH - untrack(() => squareH)
    squareH = Math.max(110, Math.min(300, sideH - 16 - 10 - rest - LAYERS_MIN_H))
  })
  /** Width of the bar under the selection, once it is drawn. */
  let selBarW = $state(0)
  let cursor = $state<{ x: number; y: number } | null>(null)
  let busy = $state<string | null>(null)
  let jobId = $state<string | null>(null)
  let menu = $state<string | null>(null)
  let dialog = $state<Dialog>(null)
  /** Filter > Camera Raw is open on this effect layer: its panel takes the right column. */
  let rawEdit = $state.raw<{ doc: EditorDoc; layer: Layer; created: boolean; original: Record<string, number | boolean | string> } | null>(null)
  let rawPicking = $state(false)
  /** Image > Delete color waits for a click on the picture. */
  let deletePicking = $state(false)
  let replacePicking = $state(false)
  type DialogKind = NonNullable<Dialog>
  type DialogPosition = { kind: DialogKind; x: number; y: number }
  let dialogPosition = $state<DialogPosition | null>(null)

  function draggableDialog(node: HTMLDivElement, initialKind: DialogKind) {
    const scrim = node.parentElement!
    let kind = initialKind
    let frame = 0
    let drag: { id: number; x: number; y: number; left: number; top: number } | null = null

    function savedPosition(): DialogPosition | null {
      try {
        const value = JSON.parse(localStorage.getItem(`morytools.editor.dialog.${kind}.position`) ?? 'null')
        return Number.isFinite(value?.x) && Number.isFinite(value?.y) ? { kind, x: value.x, y: value.y } : null
      } catch {
        return null
      }
    }

    function place(restore = false): void {
      if (dialog !== kind) return
      const current = restore ? savedPosition() : dialogPosition?.kind === kind ? dialogPosition : savedPosition()
      const maxX = Math.max(0, scrim.clientWidth - node.offsetWidth)
      const maxY = Math.max(0, scrim.clientHeight - node.offsetHeight)
      dialogPosition = {
        kind,
        // Recolor opens at the right edge, so the picture it changes stays in view.
        x: Math.max(0, Math.min(maxX, current?.x ?? (kind === 'recolor' ? maxX : maxX / 2))),
        y: Math.max(0, Math.min(maxY, current?.y ?? maxY / 2)),
      }
    }

    function schedulePlace(): void {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => place(true))
    }

    function pointerDown(e: PointerEvent): void {
      if (e.button !== 0 || (e.target !== node && !(e.target instanceof HTMLElement && e.target.closest('h3')))) return
      const rect = node.getBoundingClientRect()
      const parent = scrim.getBoundingClientRect()
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY, left: rect.left - parent.left, top: rect.top - parent.top }
      node.setPointerCapture(e.pointerId)
      e.preventDefault()
    }

    function pointerMove(e: PointerEvent): void {
      if (!drag || e.pointerId !== drag.id) return
      const maxX = Math.max(0, scrim.clientWidth - node.offsetWidth)
      const maxY = Math.max(0, scrim.clientHeight - node.offsetHeight)
      dialogPosition = {
        kind,
        x: Math.max(0, Math.min(maxX, drag.left + e.clientX - drag.x)),
        y: Math.max(0, Math.min(maxY, drag.top + e.clientY - drag.y)),
      }
    }

    function pointerEnd(e: PointerEvent): void {
      if (!drag || e.pointerId !== drag.id) return
      drag = null
      if (dialogPosition?.kind === kind) {
        localStorage.setItem(`morytools.editor.dialog.${kind}.position`, JSON.stringify({ x: dialogPosition.x, y: dialogPosition.y }))
      }
    }

    const observer = new ResizeObserver(() => place())
    observer.observe(scrim)
    observer.observe(node)
    node.addEventListener('pointerdown', pointerDown)
    node.addEventListener('pointermove', pointerMove)
    node.addEventListener('pointerup', pointerEnd)
    node.addEventListener('pointercancel', pointerEnd)
    schedulePlace()
    return {
      update(nextKind: DialogKind) {
        if (kind !== nextKind) {
          kind = nextKind
          drag = null
          schedulePlace()
        }
      },
      destroy() {
        cancelAnimationFrame(frame)
        observer.disconnect()
        node.removeEventListener('pointerdown', pointerDown)
        node.removeEventListener('pointermove', pointerMove)
        node.removeEventListener('pointerup', pointerEnd)
        node.removeEventListener('pointercancel', pointerEnd)
      },
    }
  }
  let space = $state(false)
  /** Alt is held: the brush, pencil and bucket pick colors meanwhile. */
  let alt = $state(false)

  // Dialog fields.
  let dlgWidth = $state(1920)
  let dlgHeight = $state(1080)
  let dlgKeep = $state(true)
  // New picture (3.0.0, author): the common sizes as presets, then still
  // editable; with "keep proportions" one side follows the other. 3.0.5,
  // author: one preset per proportion (÷2 and ×2 give the other sizes), and
  // a small preview of the sheet, as in Photoshop.
  const NEW_PRESETS: { w: number; h: number; name: string }[] = [
    { w: 1024, h: 1024, name: 'square' },
    { w: 1920, h: 1080, name: 'fullHd' },
    { w: 1080, h: 1920, name: 'story' },
    { w: 1600, h: 1200, name: 'classic' },
    { w: 1080, h: 1350, name: 'portrait' },
    { w: 2480, h: 3508, name: 'a4' },
    { w: 1500, h: 500, name: 'banner' },
  ]
  /** The preview's sheet, fitted into its well (px). */
  const NEW_PREVIEW = { w: 132, h: 100 }
  const newSheet = $derived.by(() => {
    const w = Math.max(1, dlgWidth || 1)
    const h = Math.max(1, dlgHeight || 1)
    const k = Math.min(NEW_PREVIEW.w / w, NEW_PREVIEW.h / h)
    return { w: Math.max(2, Math.round(w * k)), h: Math.max(2, Math.round(h * k)) }
  })
  let newKeep = $state(false)
  /** Width over height that "keep proportions" holds. */
  let newRatio = $state(16 / 9)

  /** "16:9" for 1920 x 1080; A4 has no small ratio and gets its own name. */
  function ratioText(w: number, h: number): string {
    const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a)
    const g = gcd(w, h) || 1
    const a = w / g
    const b = h / g
    return a <= 32 && b <= 32 ? `${a}:${b}` : (w / h).toFixed(2)
  }

  function pickNewPreset(p: { w: number; h: number }): void {
    dlgWidth = p.w
    dlgHeight = p.h
    newRatio = p.w / p.h
  }

  function scaleNew(k: number): void {
    dlgWidth = Math.max(1, Math.min(30000, Math.round(dlgWidth * k)))
    dlgHeight = Math.max(1, Math.min(30000, Math.round(dlgHeight * k)))
  }

  function setNewKeep(on: boolean): void {
    newKeep = on
    if (on && dlgWidth > 0 && dlgHeight > 0) newRatio = dlgWidth / dlgHeight
  }
  let dlgSmooth = $state(true)
  let dlgBackground = $state<'white' | 'transparent' | 'secondary'>('white')
  let dlgAmount = $state(4)
  let filterDef = $state<FilterDef | null>(null)
  let filterValues = $state<Record<string, number | boolean>>({})
  let editingLayer = $state<Layer | null>(null)
  let originalLayerParams: Record<string, number | boolean | string> = {}
  let createdLayer = false
  let fillLayer = $state<Layer | null>(null)
  let fillColorValue = $state<Rgb>([128, 128, 128])
  let originalFillColor = ''
  let createdFill = false
  let gradientLayer = $state<Layer | null>(null)
  let gradientValue = $state<GradientValue | null>(null)
  let originalGradientValue: GradientValue | null = null
  let createdGradient = false
  $effect(() => {
    const layer = fillLayer
    if (!layer || dialog !== 'fill') return
    const color = fillHex()
    if (layer.fillColor === color) return
    layer.fillColor = color
    layer.ctx.clearRect(0, 0, layer.width, layer.height)
    layer.ctx.fillStyle = color
    layer.ctx.fillRect(0, 0, layer.width, layer.height)
    layer.touch()
    requestRender()
  })

  /**
   * The text being typed: a new one, or the text layer `layer` opened again
   * (that layer is hidden meanwhile). `m` maps the text's own pixels to the
   * document (D-105): a text scaled or turned before is typed scaled or turned.
   */
  let textEdit = $state<(TextData & { m: Affine; layer: Layer | null }) | null>(null)
  /** The text box's own size on screen, before its turn: where the options bar goes under a turned text. */
  let textBoxW = $state(0)
  let textBoxH = $state(0)
  /** Stands in for a text layer while it is open for editing. */
  const EMPTY = newCanvas(1, 1)
  /** The text tool is over a text layer (the pointer becomes a text cursor). */
  let overText = $state(false)
  let textArea: HTMLTextAreaElement | undefined = $state()

  let screen: HTMLCanvasElement | undefined = $state()
  let stage: HTMLDivElement | undefined = $state()
  let renderer: Renderer | null = null
  let raf = 0
  let antsPhase = 0

  /** Where Ctrl+C took pixels from, and the size of that document: a paste of the same size into one like it lands there again. */
  let lastCopy: { x: number; y: number; width: number; height: number; docWidth: number; docHeight: number } | null = null

  // Pointer gestures.
  type Gesture =
    | { kind: 'pan'; id: number; x: number; y: number; panX: number; panY: number }
    | { kind: 'quick'; id: number; points: { x: number; y: number }[]; done: number; add: boolean; before: Mask | null; frame: number }
    | { kind: 'stroke'; id: number; stroke: Stroke; scratch: HTMLCanvasElement }
    | { kind: 'rect'; id: number; tool: 'marquee' | 'ellipse' | 'shape' | 'gradient' | 'crop'; x0: number; y0: number; x1: number; y1: number; mode: CombineMode }
    | { kind: 'lasso'; id: number; points: { x: number; y: number }[]; mode: CombineMode }
    | { kind: 'cropEdit'; id: number; edges: CropEdges; from: { x: number; y: number }; start: Rect }
    | {
        kind: 'move'
        id: number
        layer: Layer
        x0: number
        y0: number
        dx: number
        dy: number
        float: HTMLCanvasElement | null
        clip: HTMLCanvasElement | null
        /** Reused every frame while selected pixels are dragged. */
        scratch: HTMLCanvasElement | null
        /** Whole layers dragged together (the picked ones); empty when pixels are lifted. */
        layers: Layer[]
      }
    | { kind: 'pick'; id: number; secondary: boolean }
    | {
        kind: 'retouch'
        id: number
        layer: Layer
        img: ImageData
        source: ImageData | null
        before: PixelSnapshot
        label: string | null
        last: { x: number; y: number }
        carry: number
        smudge: SmudgeState | null
        pending: { x: number; y: number }[]
        pendingIndex: number
        frame: number
        released: boolean
        /** Liquify: the timer that keeps warping while the brush is held still. */
        hold?: number
      }
    | {
        kind: 'xform'
        id: number
        handle: Handle
        from: { x: number; y: number }
        start: TransformState
        /** Pressed outside the box: a click there (no drag) applies the transform and drops the selection. */
        outside: boolean
        /** The pointer has gone past the click slop; until then the box stays put. */
        dragged: boolean
      }
  let gesture = $state.raw<Gesture | null>(null)
  let polygon = $state<{ points: { x: number; y: number }[]; mode: CombineMode } | null>(null)
  /** Magnetic lasso in progress: the outline follows edges from the last anchor. */
  let magnetic = $state.raw<{ lasso: MagneticLasso; path: { x: number; y: number }[]; mode: CombineMode } | null>(null)
  /**
   * Quick selection session: strokes keep adding to one QuickSelect while the
   * selection is the one it made; any other change of selection starts anew.
   */
  let quick: { qs: QuickSelect; base: Mask | null; result: Mask | null } | null = null
  let lastPaint: { x: number; y: number } | null = null

  const options = $derived(tool === 'pencil' ? pencil : tool === 'eraser' ? eraser : brush)
  const isRetouch = $derived(tool === 'smudge' || tool === 'blurBrush' || tool === 'sharpen' || tool === 'clone' || tool === 'dodge')
  const isLiquify = $derived(tool === 'twirl' || tool === 'bloat')
  /** Diameter of the circle drawn under the pointer. */
  const cursorSize = $derived(isLiquify ? liquify.size : isRetouch ? retouch.size : options.size)
  /**
   * The pointer in screen pixels over the canvas. The brush outline is an
   * element placed from it straight away, not drawn with the next frame: on a
   * heavy picture or while the wheel scrolls, a ring drawn into the frame
   * trailed the pointer and jumped to it (author, 2026-11-05). Over it the
   * system crosshair is hidden.
   */
  let pointerAt = $state<{ left: number; top: number } | null>(null)
  const ring = $derived.by(() => {
    if (!pointerAt || !doc || space || xform || picking || rawEdit) return null
    if (!(tool === 'brush' || tool === 'pencil' || tool === 'eraser' || tool === 'quickSelect' || isRetouch || isLiquify)) return null
    const d = cursorSize * view.zoom
    return d >= 6 ? { ...pointerAt, d } : null
  })
  /** The pointer is a color picker: the tool itself, or Alt with a painting tool. */
  const picking = $derived(
    !!doc && !rawEdit && !space && !xform && !textEdit && (deletePicking || replacePicking || tool === 'eyedropper' || (alt && (tool === 'brush' || tool === 'pencil' || tool === 'bucket'))),
  )
  /** The swatch beside the picker: the color under the pointer and where to draw it. */
  const pickAt = $derived.by(() => {
    if (!picking || !cursor) return null
    void steps
    const color = sample(cursor)
    return { left: cursor.x * view.zoom + view.panX, top: cursor.y * view.zoom + view.panY, color }
  })
  const canUndo = $derived.by(() => {
    void steps
    return history.canUndo
  })
  const canRedo = $derived.by(() => {
    void steps
    return history.canRedo
  })

  // ---- helpers --------------------------------------------------------------------

  function hex([r, g, b]: Rgb): string {
    return '#' + [r, g, b].map((n) => n.toString(16).padStart(2, '0')).join('')
  }

  function css([r, g, b]: Rgb, a = 1): string {
    return `rgba(${r},${g},${b},${a})`
  }

  function stepDone(): void {
    steps++
    requestRender()
  }

  /** Runs `fn` with its History steps named `label`, then gives the outer name back. */
  function labeled<T>(label: string, fn: () => T): T {
    const outer = history.label
    history.label = label
    try {
      return fn()
    } finally {
      history.label = outer
    }
  }

  /** A menu item's name as a History step: without the dots of a dialog. */
  function stepName(label: string): string {
    return label.replace(/…$/, '')
  }

  function token(name: string, fallback: string): string {
    if (!stage) return fallback
    return getComputedStyle(stage).getPropertyValue(name).trim() || fallback
  }

  function requestRender(): void {
    if (raf) return
    raf = requestAnimationFrame(frame)
  }

  /** Mouse position → document pixels. */
  function toDoc(e: { clientX: number; clientY: number }): { x: number; y: number } {
    const r = screen!.getBoundingClientRect()
    return { x: (e.clientX - r.left - view.panX) / view.zoom, y: (e.clientY - r.top - view.panY) / view.zoom }
  }

  function fit(): void {
    if (!doc || !screen) return
    const w = screen.clientWidth
    const h = screen.clientHeight
    const zoom = Math.min(1, (w - 48) / doc.width, (h - 48) / doc.height)
    view = { zoom, panX: Math.round((w - doc.width * zoom) / 2), panY: Math.round((h - doc.height * zoom) / 2) }
    requestRender()
  }

  function zoomAt(factor: number, sx?: number, sy?: number): void {
    if (!screen) return
    const cx = sx ?? screen.clientWidth / 2
    const cy = sy ?? screen.clientHeight / 2
    const zoom = Math.min(64, Math.max(0.02, view.zoom * factor))
    const k = zoom / view.zoom
    view = { zoom, panX: cx - (cx - view.panX) * k, panY: cy - (cy - view.panY) * k }
    requestRender()
  }

  // ---- scrollbars -------------------------------------------------------------------
  // Native scroll strips under and beside the canvas (author, 2026-11-05), so they
  // get the app's steel slider. They map to the pan: the picture can go until
  // SCROLL_PAD px of pasteboard show past its far edge. A picture that fits can still
  // be moved, from one side of the viewport to the other, so the slider never loses its
  // thumb at small zoom (author, 2026-11-05); its middle keeps the picture centred.
  // Panning past that (hand tool) pins the slider to its end.

  const SCROLL_PAD = 48
  /** Thickness of a strip: the ::-webkit-scrollbar size in global.css. */
  const SCROLL_BAR = 14
  let hScroll: HTMLDivElement | undefined = $state()
  let vScroll: HTMLDivElement | undefined = $state()
  let hTrack = $state(0)
  let vTrack = $state(0)
  /** scrollLeft/Top this code set last: their scroll events are not the user's. */
  let hSet = -1
  let vSet = -1

  /** Pan range on one axis: `hi` is the pan at the start of the strip, `range` its length. */
  function scrollAxis(size: number, viewport: number): { hi: number; range: number } {
    const centre = (viewport - size) / 2
    const far = viewport - size - SCROLL_PAD
    // At least SCROLL_PAD of travel either side of centre, so a picture that just
    // fits does not get a strip with nothing to drag.
    const hi = Math.max(SCROLL_PAD, far, centre + SCROLL_PAD)
    const lo = Math.min(SCROLL_PAD, far, centre - SCROLL_PAD)
    return { hi, range: Math.max(0, hi - lo) }
  }

  const hAxis = $derived(doc && screen ? scrollAxis(doc.width * view.zoom, viewW - SCROLL_BAR) : { hi: 0, range: 0 })
  const vAxis = $derived(doc && screen ? scrollAxis(doc.height * view.zoom, viewH - SCROLL_BAR) : { hi: 0, range: 0 })

  $effect(() => {
    const x = Math.min(hAxis.range, Math.max(0, hAxis.hi - view.panX))
    const y = Math.min(vAxis.range, Math.max(0, vAxis.hi - view.panY))
    void hTrack
    void vTrack
    if (hScroll && Math.abs(hScroll.scrollLeft - x) >= 1) {
      hScroll.scrollLeft = x
      hSet = hScroll.scrollLeft
    }
    if (vScroll && Math.abs(vScroll.scrollTop - y) >= 1) {
      vScroll.scrollTop = y
      vSet = vScroll.scrollTop
    }
  })

  function onHScroll(): void {
    if (!hScroll || Math.abs(hScroll.scrollLeft - hSet) < 1) return
    hSet = hScroll.scrollLeft
    view = { ...view, panX: hAxis.hi - hScroll.scrollLeft }
    requestRender()
  }

  function onVScroll(): void {
    if (!vScroll || Math.abs(vScroll.scrollTop - vSet) < 1) return
    vSet = vScroll.scrollTop
    view = { ...view, panY: vAxis.hi - vScroll.scrollTop }
    requestRender()
  }

  function actualSize(): void {
    if (!doc || !screen) return
    view = { zoom: 1, panX: Math.round((screen.clientWidth - doc.width) / 2), panY: Math.round((screen.clientHeight - doc.height) / 2) }
    requestRender()
  }

  // Selection derived data: the clip canvas (alpha = coverage) and the outline.
  let clipFor: Mask | null = null
  let clipCanvas: HTMLCanvasElement | null = null
  let outlineFor: Mask | null = null
  let outline: Float32Array[] = []

  function selectionClip(): HTMLCanvasElement | null {
    const m = doc?.selection ?? null
    if (!m) return null
    if (clipFor !== m) {
      const c = newCanvas(m.width, m.height)
      const g = ctx2d(c)
      const img = g.createImageData(m.width, m.height)
      const d = img.data
      for (let i = 0, j = 3; i < m.data.length; i++, j += 4) {
        d[j - 3] = 255
        d[j - 2] = 255
        d[j - 1] = 255
        d[j] = m.data[i]!
      }
      g.putImageData(img, 0, 0)
      clipCanvas = c
      clipFor = m
    }
    return clipCanvas
  }

  function selectionOutline(): Float32Array[] {
    const m = selPreview ?? doc?.selection ?? null
    if (!m) return []
    if (outlineFor !== m) {
      outline = maskOutline(m)
      outlineFor = m
    }
    return outline
  }

  /** The active layer, or a toast why it cannot be painted on. */
  function paintable(): Layer | null {
    const l = doc?.layer
    if (!l) return null
    if (l.locked) {
      toast(t('editor.layerLocked'))
      return null
    }
    if (!l.visible) {
      toast(t('editor.layerHidden'))
      return null
    }
    if (l.kind === 'smart') {
      toast(t('editor.smart.paint'))
      return null
    }
    if (l.kind === 'text') {
      toast(t('editor.text.paint'))
      return null
    }
    // A baked filter is a picture of where it acts; fills and gradients are
    // objects the eraser can cut; a live filter has to be baked first (author).
    if (l.kind !== 'raster' && !l.baked && !((l.kind === 'fill' || l.kind === 'gradient') && tool === 'eraser')) {
      toast(t(isEffectKind(l) ? 'editor.bakeFirst' : 'editor.nonRasterPaint'))
      return null
    }
    return l
  }

  /** The active layer's pixels over the document rect (the layer is grown to cover it first). */
  function layerPixels(l: Layer): ImageData {
    l.cover(doc!.bounds())
    return l.ctx.getImageData(-l.x, -l.y, doc!.width, doc!.height)
  }

  function modeFrom(e: { shiftKey: boolean; altKey: boolean }): CombineMode {
    if (e.shiftKey && e.altKey) return 'intersect'
    if (e.shiftKey) return 'add'
    if (e.altKey) return 'subtract'
    return selMode
  }

  // ---- rendering ----------------------------------------------------------------

  function frame(): void {
    raf = 0
    if (!renderer || !doc || !screen) return
    const g = gesture
    renderer.draw(
      doc,
      view,
      (layer) => {
        if (g?.kind === 'stroke' && g.stroke.layer === layer) {
          const s = g.scratch
          const c = ctx2d(s)
          c.globalCompositeOperation = 'copy'
          c.globalAlpha = 1
          c.drawImage(layer.canvas, layer.x, layer.y)
          c.globalCompositeOperation = 'source-over'
          g.stroke.apply(c, 0, 0, selectionClip())
          return { canvas: s, x: 0, y: 0 }
        }
        // A retouch stroke changes the layer every frame: shown as a stand-in,
        // so the compositor keeps the picture below once and stores nothing
        // above (2026-11-06: a smudge under two gradient maps cached ~5
        // document-sized canvases a frame and exhausted video memory).
        if (g?.kind === 'retouch' && g.layer === layer) return { canvas: layer.canvas, x: layer.x, y: layer.y }
        if (filterPreview && filterPreview.layer === layer) return filterPreview
        if (textEdit?.layer === layer) return { canvas: EMPTY, x: 0, y: 0 }
        if (xform?.gradient && xform.layer === layer) return null
        if (xform && xform.layer === layer) {
          const x = xform
          const s = newCanvas(doc!.width, doc!.height)
          const c = ctx2d(s)
          if (x.clip) {
            c.drawImage(layer.canvas, layer.x, layer.y)
            c.globalCompositeOperation = 'destination-out'
            c.drawImage(x.clip, 0, 0)
            c.globalCompositeOperation = 'source-over'
          }
          if (x.state.quad) {
            drawWarped(c, x.source, x.state.box, x.state.quad)
            return { canvas: s, x: 0, y: 0 }
          }
          // A text is shown drawn from its words while it scales, as it will be applied.
          if (x.layer.text) {
            paintText(c, x.layer.text.data, x.state.m)
            return { canvas: s, x: 0, y: 0 }
          }
          const m = x.state.m
          c.setTransform(m.a, m.b, m.c, m.d, m.e, m.f)
          c.imageSmoothingQuality = 'high'
          c.drawImage(x.source, x.state.box.x, x.state.box.y)
          return { canvas: s, x: 0, y: 0 }
        }
        if (g?.kind === 'move' && !g.float && g.layers.includes(layer)) return { canvas: layer.canvas, x: layer.x + g.dx, y: layer.y + g.dy }
        if (g?.kind === 'move' && g.layer === layer) {
          if (!g.float || !g.scratch) return { canvas: layer.canvas, x: layer.x + g.dx, y: layer.y + g.dy }
          const s = g.scratch
          const c = ctx2d(s)
          c.clearRect(0, 0, s.width, s.height)
          c.drawImage(layer.canvas, layer.x, layer.y)
          if (g.clip) {
            // The lifted pixels leave a hole until they are dropped.
            c.globalCompositeOperation = 'destination-out'
            c.drawImage(g.clip, 0, 0)
            c.globalCompositeOperation = 'source-over'
          }
          c.drawImage(g.float, g.dx, g.dy)
          return { canvas: s, x: 0, y: 0 }
        }
        return null
      },
      { light: token('--editor-checker-light', '#fff'), dark: token('--editor-checker-dark', '#ccc') },
    )
    renderer.grid(doc, view, token('--overlay-1', 'rgba(255,255,255,0.07)'))
    drawOverlays()
  }

  function drawOverlays(): void {
    if (!renderer || !doc) return
    const ctx = renderer.context()
    const g = gesture
    // Selection outline; while moving pixels it rides along.
    let lines = selectionOutline()
    if (g?.kind === 'move' && g.float && lines.length > 0) {
      lines = lines.map((l) => {
        const c = new Float32Array(l.length)
        for (let i = 0; i < l.length; i += 2) {
          c[i] = l[i]! + g.dx
          c[i + 1] = l[i + 1]! + g.dy
        }
        return c
      })
    }
    // Under a free transform of selected pixels the outline goes through the same
    // matrix, so it stays round the pixels (it is the selection after Enter anyway).
    if (xform?.clip && lines.length > 0) {
      const m = xform.state.m
      const b = xform.state.box
      const H = xform.state.quad ? squareToQuad(xform.state.quad) : null
      lines = lines.map((l) => {
        const c = new Float32Array(l.length)
        for (let i = 0; i < l.length; i += 2) {
          const x = l[i]!
          const y = l[i + 1]!
          if (H) {
            const q = project(H, (x - b.x) / (b.width || 1), (y - b.y) / (b.height || 1))
            c[i] = q.x
            c[i + 1] = q.y
          } else {
            c[i] = m.a * x + m.c * y + m.e
            c[i + 1] = m.b * x + m.d * y + m.f
          }
        }
        return c
      })
    }
    renderer.ants(lines, view, antsPhase)

    const sx = (x: number) => view.panX + x * view.zoom
    const sy = (y: number) => view.panY + y * view.zoom
    ctx.save()
    ctx.lineWidth = 1
    if (snapGuides && (gesture?.kind === 'move' || gesture?.kind === 'xform' || gesture?.kind === 'rect')) {
      // Smart-guide lines across the whole view where the drag stuck.
      ctx.strokeStyle = token('--hazard', '#e8b400')
      ctx.beginPath()
      if (snapGuides.x !== null) {
        const x = Math.round(sx(snapGuides.x)) + 0.5
        ctx.moveTo(x, 0)
        ctx.lineTo(x, ctx.canvas.height)
      }
      if (snapGuides.y !== null) {
        const y = Math.round(sy(snapGuides.y)) + 0.5
        ctx.moveTo(0, y)
        ctx.lineTo(ctx.canvas.width, y)
      }
      ctx.stroke()
    }
    if (g?.kind === 'rect') {
      const x = Math.min(g.x0, g.x1)
      const y = Math.min(g.y0, g.y1)
      const w = Math.abs(g.x1 - g.x0)
      const h = Math.abs(g.y1 - g.y0)
      ctx.strokeStyle = '#000'
      ctx.setLineDash([4, 4])
      ctx.beginPath()
      if (g.tool === 'gradient' || (g.tool === 'shape' && shapeKind === 'line')) {
        ctx.moveTo(sx(g.x0), sy(g.y0))
        ctx.lineTo(sx(g.x1), sy(g.y1))
      } else if (g.tool === 'ellipse' || (g.tool === 'shape' && shapeKind === 'ellipse')) {
        ctx.ellipse(sx(x + w / 2), sy(y + h / 2), (w * view.zoom) / 2, (h * view.zoom) / 2, 0, 0, Math.PI * 2)
      } else if (g.tool === 'shape' && (shapeKind === 'triangle' || shapeKind === 'hexagon')) {
        for (const [i, pt] of shapePoints(shapeKind, { x, y, width: w, height: h }).entries()) (i === 0 ? ctx.moveTo(sx(pt.x), sy(pt.y)) : ctx.lineTo(sx(pt.x), sy(pt.y)))
        ctx.closePath()
      } else {
        ctx.rect(Math.round(sx(x)) + 0.5, Math.round(sy(y)) + 0.5, Math.round(w * view.zoom), Math.round(h * view.zoom))
      }
      ctx.stroke()
      ctx.strokeStyle = '#fff'
      ctx.lineDashOffset = 4
      ctx.stroke()
    }
    const pts = g?.kind === 'lasso' ? g.points : (polygon?.points ?? magnetic?.path)
    if (pts && pts.length > 0) {
      ctx.strokeStyle = '#000'
      ctx.setLineDash([4, 4])
      ctx.beginPath()
      ctx.moveTo(sx(pts[0]!.x), sy(pts[0]!.y))
      for (const p of pts) ctx.lineTo(sx(p.x), sy(p.y))
      if (polygon && cursor) ctx.lineTo(sx(cursor.x), sy(cursor.y))
      ctx.stroke()
      ctx.strokeStyle = '#fff'
      ctx.lineDashOffset = 4
      ctx.stroke()
    }
    const cr = g?.kind === 'rect' && g.tool === 'crop' ? null : cropRect
    if (cr) {
      const x0 = sx(cr.x)
      const y0 = sy(cr.y)
      const w = cr.width * view.zoom
      const h = cr.height * view.zoom
      ctx.save()
      if (cropStretch) {
        // Ctrl: the picture is stretched into the frame instead of cut.
        const pic = renderer.picture(doc)
        ctx.fillStyle = token('--well-0', '#1b1b1b')
        ctx.fillRect(sx(0), sy(0), doc.width * view.zoom, doc.height * view.zoom)
        if (pic) {
          ctx.imageSmoothingEnabled = true
          ctx.imageSmoothingQuality = 'high'
          ctx.drawImage(pic, x0, y0, w, h)
        }
      }
      ctx.fillStyle = 'rgba(0,0,0,0.55)'
      ctx.beginPath()
      ctx.rect(0, 0, ctx.canvas.width, ctx.canvas.height)
      ctx.rect(x0, y0, w, h)
      ctx.fill('evenodd')
      ctx.setLineDash([])
      // A heavier frame than a selection's: it is the picture's edge to be (author, 2.7.13).
      const fx = Math.round(x0)
      const fy = Math.round(y0)
      const fw = Math.round(w)
      const fh = Math.round(h)
      ctx.lineWidth = 4
      ctx.strokeStyle = 'rgba(0,0,0,0.8)'
      ctx.strokeRect(fx, fy, fw, fh)
      ctx.lineWidth = 2
      ctx.strokeStyle = '#fff'
      ctx.strokeRect(fx, fy, fw, fh)
      ctx.lineWidth = 1
      ctx.fillStyle = '#fff'
      ctx.strokeStyle = '#000'
      for (const hx of [fx, fx + Math.round(fw / 2), fx + fw])
        for (const hy of [fy, fy + Math.round(fh / 2), fy + fh]) {
          if (hx !== fx && hx !== fx + fw && hy !== fy && hy !== fy + fh) continue
          ctx.fillRect(hx - 5, hy - 5, 10, 10)
          ctx.strokeRect(hx - 4.5, hy - 4.5, 9, 9)
        }
      // Rule of thirds, as Photoshop draws it.
      ctx.strokeStyle = 'rgba(255,255,255,0.35)'
      ctx.beginPath()
      for (let i = 1; i < 3; i++) {
        ctx.moveTo(x0 + (w * i) / 3, y0)
        ctx.lineTo(x0 + (w * i) / 3, y0 + h)
        ctx.moveTo(x0, y0 + (h * i) / 3)
        ctx.lineTo(x0 + w, y0 + (h * i) / 3)
      }
      ctx.stroke()
      ctx.restore()
    }
    if (xform) {
      const q = corners(xform.state)
      ctx.setLineDash([])
      ctx.strokeStyle = '#000'
      ctx.lineWidth = 1
      ctx.beginPath()
      q.forEach((pt, i) => (i === 0 ? ctx.moveTo(sx(pt.x), sy(pt.y)) : ctx.lineTo(sx(pt.x), sy(pt.y))))
      ctx.closePath()
      ctx.stroke()
      const hp = handlePoints(xform.state, view.zoom)
      for (const [name, pt] of Object.entries(hp) as [Handle, { x: number; y: number }][]) {
        if (name === 'move') continue
        ctx.fillStyle = '#fff'
        ctx.strokeStyle = '#000'
        ctx.beginPath()
        if (name === 'rotate') ctx.arc(sx(pt.x), sy(pt.y), 4.5, 0, Math.PI * 2)
        else ctx.rect(Math.round(sx(pt.x)) - 3.5, Math.round(sy(pt.y)) - 3.5, 7, 7)
        ctx.fill()
        ctx.stroke()
      }
    }
    if (tool === 'clone' && cloneSource) {
      const cx = sx(cloneSource.x)
      const cy = sy(cloneSource.y)
      ctx.setLineDash([])
      ctx.strokeStyle = 'rgba(255,255,255,0.9)'
      ctx.beginPath()
      ctx.moveTo(cx - 7, cy)
      ctx.lineTo(cx + 7, cy)
      ctx.moveTo(cx, cy - 7)
      ctx.lineTo(cx, cy + 7)
      ctx.stroke()
    }
    // While a layer is dragged the system cursor is hidden and this one is
    // drawn in the same frame as the pixels, so the two move together.
    if (g?.kind === 'move' && cursor) drawMoveCursor(ctx, sx(cursor.x), sy(cursor.y))
    if (rotateCursor && cursor && xform) {
      const c = xformCenter(xform.state)
      drawRotateCursor(ctx, sx(cursor.x), sy(cursor.y), Math.atan2(cursor.y - c.y, cursor.x - c.x))
    }
    if (g?.kind === 'xform' && g.dragged && xform && cursor) {
      const label = xformDegrees(g.start, xform.state, g.handle)
      if (label) drawLabel(ctx, label, sx(cursor.x) + 18, sy(cursor.y) + 22)
    }
    ctx.restore()
  }

  /**
   * The turn cursor over the ring round a free-transform box (author,
   * 2026-11-11): a short arc with a head at each end, bent round the box;
   * `angle` points from the box's centre to the pointer. Drawn like the move
   * cursor, white with a dark edge; the hotspot is the middle of the arc.
   */
  function drawRotateCursor(ctx: CanvasRenderingContext2D, x: number, y: number, angle: number): void {
    const r = 10
    const span = 0.8
    const head = 3.5
    const cx = x - Math.cos(angle) * r
    const cy = y - Math.sin(angle) * r
    ctx.save()
    ctx.setLineDash([])
    ctx.lineCap = 'round'
    ctx.lineJoin = 'round'
    ctx.beginPath()
    ctx.arc(cx, cy, r, angle - span, angle + span)
    for (const side of [-1, 1]) {
      const a = angle + side * span
      const ex = cx + Math.cos(a) * r
      const ey = cy + Math.sin(a) * r
      // Onward along the arc at its end, and across it.
      const tx = -Math.sin(a) * side
      const ty = Math.cos(a) * side
      const nx = Math.cos(a)
      const ny = Math.sin(a)
      ctx.moveTo(ex - tx * head + nx * head, ey - ty * head + ny * head)
      ctx.lineTo(ex, ey)
      ctx.lineTo(ex - tx * head - nx * head, ey - ty * head - ny * head)
    }
    ctx.strokeStyle = 'rgba(0,0,0,0.85)'
    ctx.lineWidth = 3.5
    ctx.stroke()
    ctx.strokeStyle = '#fff'
    ctx.lineWidth = 1.5
    ctx.stroke()
    ctx.restore()
  }

  /** The four-arrow move cursor, white with a dark edge, centred on (x, y). */
  function drawMoveCursor(ctx: CanvasRenderingContext2D, x: number, y: number): void {
    const arm = 9
    const head = 3.5
    ctx.save()
    ctx.setLineDash([])
    ctx.lineCap = 'round'
    ctx.lineJoin = 'round'
    ctx.beginPath()
    for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]] as const) {
      const ex = x + dx * arm
      const ey = y + dy * arm
      ctx.moveTo(x, y)
      ctx.lineTo(ex, ey)
      ctx.moveTo(ex - dx * head + dy * head, ey - dy * head + dx * head)
      ctx.lineTo(ex, ey)
      ctx.lineTo(ex - dx * head - dy * head, ey - dy * head - dx * head)
    }
    ctx.strokeStyle = 'rgba(0,0,0,0.85)'
    ctx.lineWidth = 3.5
    ctx.stroke()
    ctx.strokeStyle = '#fff'
    ctx.lineWidth = 1.5
    ctx.stroke()
    ctx.restore()
  }

  // ---- documents ---------------------------------------------------------------

  /** The document on screen is still to be fitted to the view: its first frame has not come. */
  let unfitted = false

  /** Puts `d` with its History on screen; the view given, or fitted. */
  function showDoc(d: EditorDoc, h: History, at: View | null): void {
    dropInProgress()
    doc = d
    history = h
    steps++
    unfitted = !at
    if (at) {
      view = { ...at }
      requestRender()
    } else
      requestAnimationFrame(() => {
        if (unfitted) fit()
        unfitted = false
      })
  }

  /** What was going on in the document on screen does not go on in the next one. */
  function dropInProgress(): void {
    xform = null
    textEdit = null
    polygon = null
    magnetic = null
    quick = null
    liveShape = null
    selPreview = null
    filterPreview = null
    snapGuides = null
    moveSnap = null
    rectSnap = null
    xformSnap = null
    lastPaint = null
    clipFor = null
    outlineFor = null
    menu = null
  }

  // ---- open documents (D-104) ----------------------------------------------------

  /** A dialog, a question, a pick on the picture or a drag holds the document on screen where it is. */
  const docHeld = $derived(!!dialog || !!rawEdit || deletePicking || replacePicking || !!confirmState.current)
  /** The same for what has no window of its own: a Save as dialog of Windows, a copy on its way. */
  let keeping = 0

  async function keep<T>(fn: () => Promise<T>): Promise<T> {
    keeping++
    try {
      return await fn()
    } finally {
      keeping--
    }
  }

  function canLeaveDoc(): boolean {
    return !docHeld && !gesture && keeping === 0
  }

  function unsaved(tab: DocTab): boolean {
    return !!(tab.id === tabId ? doc : tab.parked.doc)?.dirty
  }

  const docTabs = $derived(
    tabs.map((tab) => ({ id: String(tab.id), name: tab.root.name, icon: ICON_PICTURE, hint: tab.path ?? undefined, dirty: unsaved(tab) })),
  )

  /** Untitled, Untitled 2 …: new pictures are told apart in the strip. */
  function untitledName(): string {
    const base = t('editor.untitled')
    const taken = new Set(tabs.map((tab) => tab.root.name))
    let name = base
    for (let n = 2; taken.has(name); n++) name = `${base} ${n}`
    return name
  }

  /** A document just made or opened: the last tab, and on screen unless something holds the one there. */
  function openDoc(d: EditorDoc, path: string | null = null): void {
    const parked: Session = { doc: d, history: new History(HISTORY_LIMIT), view: null, layeredPath: null, cloneSource: null, cloneOffset: null }
    const tab: DocTab = { id: ++lastTabId, root: d, path, parked }
    tabs = [...tabs, tab]
    if (doc && !canLeaveDoc()) return
    parkDoc()
    showTab(tab)
  }

  /** The state of the document on screen goes into its tab. */
  function parkDoc(): void {
    const tab = tabs.find((x) => x.id === tabId)
    if (!tab || !doc) return
    commitPending()
    tab.parked = { doc, history, view: unfitted ? null : { ...view }, layeredPath, cloneSource, cloneOffset }
    // What was drawn in a smart object shows in its picture as soon as you are back there.
    if (tab.smart && doc.dirty) void flushSmart(tab)
  }

  function showTab(tab: DocTab): void {
    refreshSmart(tab)
    const at = tab.parked
    tabId = tab.id
    layeredPath = at.layeredPath
    cloneSource = at.cloneSource
    cloneOffset = at.cloneOffset
    showDoc(at.doc, at.history, at.view)
  }

  function pickDoc(id: number): void {
    const tab = tabs.find((x) => x.id === id)
    if (!tab || id === tabId || busy || !canLeaveDoc()) return
    parkDoc()
    showTab(tab)
  }

  /** Ctrl+F6 / Ctrl+Shift+F6: the next or previous open document, round the end. */
  function cycleDoc(step: 1 | -1): void {
    const i = tabs.findIndex((x) => x.id === tabId)
    if (i >= 0) pickDoc(tabs[(i + step + tabs.length) % tabs.length]!.id)
  }

  /** A dragged tab: in front of `before`, or last. */
  function moveDoc(id: number, before: number | null): void {
    const tab = tabs.find((x) => x.id === id)
    if (!tab || before === id) return
    const order = tabs.filter((x) => x !== tab)
    const at = before === null ? order.length : order.findIndex((x) => x.id === before)
    if (at < 0) return
    order.splice(at, 0, tab)
    if (order.some((x, i) => x !== tabs[i])) tabs = order
  }

  /**
   * × on a tab, a middle click, Ctrl+W: the right neighbour comes up, then the
   * left one, then the empty Editor. Contents of a smart object go back to
   * their picture first, and close with it.
   */
  async function closeDoc(id: number): Promise<void> {
    if (busy || !canLeaveDoc()) return
    const was = tabId
    commitPending()
    const tab = tabs.find((x) => x.id === id)
    if (!tab) return
    const going = [...smartInside(tab), tab]
    for (const x of going) if (x.smart && unsaved(x)) await flushSmart(x)
    const lost = going.find(unsaved)
    if (lost) {
      // The question is about what is in that tab, so it is shown first.
      pickDoc(lost.id)
      if (!(await confirm(t('editor.discard'), { kind: 'warning', okLabel: t('editor.discardOk') }))) return
    }
    const i = tabs.findIndex((x) => x.id === id)
    if (i < 0) return
    const gone = new Set(going.map((x) => x.id))
    tabs = tabs.filter((x) => !gone.has(x.id))
    if (tabId === null || !gone.has(tabId)) return
    // Contents closed on screen: back to the picture they are in.
    const parent = was === id && tabs.find((x) => x.id === tab.smart?.parent)
    if (parent) return showTab(parent)
    // A document closed from behind leaves you where you were.
    const next = tabs.find((x) => x.id === was) ?? tabs[i] ?? tabs[i - 1]
    if (next) showTab(next)
    else showNoDoc()
  }

  function showNoDoc(): void {
    dropInProgress()
    tabId = null
    doc = null
    history = new History(HISTORY_LIMIT)
    layeredPath = null
    cloneSource = null
    cloneOffset = null
    steps++
    // The last picture's pixels are not kept for nothing.
    quickAnalysis = null
    filterSource = null
    renderer?.cache.clear()
  }

  /** Before the Editor's own tab closes (D-070) or an update restarts the app: one question for every picture not saved. */
  async function leaveDocs(): Promise<boolean> {
    commitPending()
    const open = tabs.find((x) => x.id === tabId)
    if (open?.smart && unsaved(open)) await flushSmart(open, true)
    const lost = tabs.filter(unsaved)
    if (lost.length === 0) return true
    if (lost.length === 1) pickDoc(lost[0]!.id)
    const message = lost.length === 1 ? t('editor.discard') : t('editor.discardMany', { names: lost.map((tab) => tab.root.name).join(', ') })
    return confirm(message, { kind: 'warning', okLabel: t('editor.discardOk') })
  }

  /** The picture went to a file of its own: the tab takes that name. */
  function savedAs(path: string): void {
    // Contents saved to a file of their own are still the contents.
    if (!doc || tabs.find((x) => x.id === tabId)?.smart) return
    doc.name = stem(path.split(/[\\/]/).pop() ?? doc.name)
    tabs = tabs.map((tab) => (tab.id === tabId ? { ...tab, path } : tab))
  }

  /** Whether a drop landed on the strip of tabs: it opens there instead of becoming a layer, as in Photoshop. */
  function onStrip(at: { x: number; y: number }): boolean {
    const r = tabStrip?.getBoundingClientRect()
    return !!r && at.x >= r.left && at.x <= r.right && at.y >= r.top && at.y <= r.bottom
  }

  // ---- layer styles (core/layerstyle.ts, D-093) -------------------------------------

  /** Kinds a style can go on (Photoshop's, less groups and live filters). */
  function styleable(l: Layer | undefined | null): l is Layer {
    return !!l && (l.kind === 'raster' || l.kind === 'smart' || l.kind === 'text' || l.kind === 'fill' || l.kind === 'gradient')
  }

  interface StyleState {
    style: LayerStyle | null
    blend: Blend
    opacity: number
    light: GlobalLight
  }
  let styleLayer = $state.raw<Layer | null>(null)
  let styleBefore: StyleState | null = null
  let styleDraft = $state.raw<LayerStyle>(emptyStyle())
  let styleBlend = $state<Blend>('normal')
  let styleOpacity = $state(1)
  let styleLight = $state.raw<GlobalLight>({ angle: 120, altitude: 30 })
  let stylePage = $state('blending')
  let stylePreview = $state(true)
  /** Copy Layer Style keeps it here for Paste Layer Style. */
  let styleClipboard: LayerStyle | null = null

  /** No effects and the default Blending Options: the layer has no style. */
  function styleEmpty(s: LayerStyle): boolean {
    return (
      s.effects.length === 0 &&
      s.fillOpacity >= 100 &&
      s.channels.every(Boolean) &&
      !s.blendInterior &&
      s.transparencyShapes &&
      s.blendIf.every((pair) => pair.every((r) => r.every((v, i) => v === FULL_RANGE[i])))
    )
  }

  /** Double-click on a layer, Layer › Blending Options, or an effect's row: the Layer Style dialog. */
  function openLayerStyle(layer: Layer, page = 'blending'): void {
    if (!doc || busy) return
    if (!styleable(layer)) {
      toast(t('editor.fx.noStyle'))
      return
    }
    commitPending()
    styleLayer = layer
    styleBefore = { style: layer.style, blend: layer.blend, opacity: layer.opacity, light: $state.snapshot(doc.light) }
    styleDraft = layer.style ? cloneStyle(layer.style) : emptyStyle()
    styleBlend = layer.blend
    styleOpacity = layer.opacity
    styleLight = $state.snapshot(doc.light)
    stylePage = page
    dialog = 'layerStyle'
  }

  /** What the dialog holds, on the canvas while Preview is on (else the layer as it was). */
  function showStyleDraft(): void {
    const l = styleLayer
    const before = styleBefore
    if (!l || !before || !doc) return
    if (stylePreview) {
      l.style = styleDraft
      l.blend = styleBlend
      l.opacity = styleOpacity
      doc.light = { ...styleLight }
    } else {
      l.style = before.style
      l.blend = before.blend
      l.opacity = before.opacity
      doc.light = { ...before.light }
    }
    requestRender()
  }

  function setStyleState(l: Layer, d: EditorDoc, s: StyleState): void {
    l.style = s.style
    l.blend = s.blend
    l.opacity = s.opacity
    d.light = { ...s.light }
    d.changed()
  }

  /** The dialog is gone: Rust lets go of the pixels it kept for its live preview. */
  function forgetStylePixels(): void {
    renderer?.cache.uploaded.clear()
    void ipc.editorStyleForget().catch(() => {})
  }

  /** OK: one History step from the layer as it was to the dialog's settings. */
  function commitLayerStyle(): void {
    const l = styleLayer
    const before = styleBefore
    const d = doc
    dialog = null
    styleLayer = null
    styleBefore = null
    forgetStylePixels()
    if (!l || !before || !d) return
    const after: StyleState = { style: styleEmpty(styleDraft) ? null : styleDraft, blend: styleBlend, opacity: styleOpacity, light: { ...styleLight } }
    setStyleState(l, d, before)
    if (JSON.stringify(before) === JSON.stringify(after)) {
      requestRender()
      return
    }
    history.label = t('editor.fx.step')
    history.execute({ do: () => setStyleState(l, d, after), undo: () => setStyleState(l, d, before) })
    stepDone()
  }

  /** Cancel (or Esc): the layer as it was. */
  function cancelLayerStyle(): void {
    const l = styleLayer
    const before = styleBefore
    dialog = null
    styleLayer = null
    styleBefore = null
    forgetStylePixels()
    if (l && before && doc) {
      l.style = before.style
      l.blend = before.blend
      l.opacity = before.opacity
      doc.light = { ...before.light }
    }
    requestRender()
  }

  /** One undoable change of a layer's style (fx eyes, Paste, Clear). */
  function setLayerStyle(layer: Layer, next: LayerStyle | null, label: string): void {
    if (!doc) return
    const before = layer.style
    const after = next && styleEmpty(next) ? null : next
    const d = doc
    history.label = label
    history.execute({
      do: () => {
        layer.style = after
        d.changed()
      },
      undo: () => {
        layer.style = before
        d.changed()
      },
    })
    stepDone()
  }

  function copyLayerStyle(): void {
    const l = doc?.layer
    if (l?.style) styleClipboard = cloneStyle(l.style)
  }

  function pasteLayerStyle(): void {
    if (!doc || !styleClipboard) return
    for (const l of doc.pickedLayers().filter(styleable)) setLayerStyle(l, cloneStyle(styleClipboard), t('editor.fx.paste'))
  }

  function clearLayerStyle(): void {
    if (!doc) return
    for (const l of doc.pickedLayers().filter((x) => x.style)) setLayerStyle(l, null, t('editor.fx.clear'))
  }

  /** Whether any of `layers` (groups included) draws a layer style: then merges wait for Rust. */
  function anyStyled(layers: Layer[]): boolean {
    return layers.some((l) => (l.visible && styleActive(l.style)) || (l.kind === 'group' && anyStyled(l.children)))
  }

  /** Runs a merge with the exact picture when a style is involved, else as it always ran. */
  async function exactMerge(layers: Layer[], label: string, run: (picture?: HTMLCanvasElement) => void, picture: () => Promise<HTMLCanvasElement>): Promise<void> {
    if (!doc || busy) return
    commitPending()
    if (!anyStyled(layers)) {
      run()
      stepDone()
      return
    }
    busy = label
    try {
      const p = await picture()
      history.label = label
      run(p)
      stepDone()
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  async function mergeDownExact(): Promise<void> {
    const d = doc
    const top = d?.layer
    const below = d ? ops.layerBelow(d) : null
    if (!d || !top || !below) return
    await exactMerge([top, below], t('editor.menu.mergeDown'), (p) => ops.mergeDown(d, history, p), () => {
      const base = below.clone(below.name)
      base.blend = 'normal'
      base.opacity = 1
      base.visible = true
      return compositeComplete(top.visible ? [base, top] : [base], d.width, d.height, runnersOf(d))
    })
  }

  async function mergeVisibleExact(): Promise<void> {
    const d = doc
    if (!d) return
    const visible = d.layers.filter((l) => l.visible)
    await exactMerge(visible, t('editor.menu.mergeVisible'), (p) => ops.mergeVisible(d, history, p), () => compositeComplete(visible, d.width, d.height, runnersOf(d)))
  }

  async function flattenExact(): Promise<void> {
    const d = doc
    if (!d) return
    await exactMerge(d.layers, t('editor.menu.flatten'), (p) => ops.flatten(d, history, t('editor.background'), null, p), () => compositeComplete(d.layers, d.width, d.height, runnersOf(d)))
  }

  /** Layer › Rasterize › Layer Style: the effects baked into the layer's pixels, the style gone. */
  async function rasterizeLayerStyle(): Promise<void> {
    const l = doc?.layer
    if (!doc || !l || !styleActive(l.style) || busy) return
    commitPending()
    const d = doc
    busy = t('editor.fx.rasterize')
    try {
      const probe = l.clone(l.name)
      probe.blend = 'normal'
      probe.opacity = 1
      probe.visible = true
      const picture = await compositeComplete([probe], d.width, d.height, runnersOf(d))
      const n = new Layer(l.name, d.width, d.height)
      n.ctx.drawImage(picture, 0, 0)
      n.blend = l.blend
      n.opacity = l.opacity
      n.visible = l.visible
      n.locked = l.locked
      history.label = t('editor.fx.rasterize')
      ops.docEdit(d, history, () => ops.swapLayer(d, l, n))
      stepDone()
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  // ---- smart objects (core/smart.ts) -------------------------------------------

  /** Layer › Convert to Smart Object: the picked layers become one. */
  async function convertSmart(): Promise<void> {
    if (!doc || busy) return
    commitPending()
    const d = doc
    busy = t('editor.smart.convert')
    try {
      if (await ops.convertToSmart(d, history, runnersOf(d), t('editor.smart.convert'))) stepDone()
      else toast(t('editor.nothingToTransform'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  /** A smart object's layers on a canvas of their own. */
  function contentsDoc(name: string, c: SmartContents, from: EditorDoc): EditorDoc {
    const inner = new EditorDoc(name, c.width, c.height, null)
    inner.color = from.color
    inner.light = { ...from.light }
    inner.layers = c.layers.map((l) => l.clone(l.name))
    inner.active = inner.layers.length - 1
    return inner
  }

  /**
   * Edit Contents: a tab of its own, right of the picture's (D-108, author: "it
   * simply opens as a new window"). Contents already open are shown.
   */
  function enterContents(layer: Layer): void {
    if (!doc || busy || !layer.smart || tabId === null || !canLeaveDoc()) return
    commitPending()
    const c = layer.smart.contents
    const open = tabs.find((x) => x.smart?.parent === tabId && x.smart.contents.id === c.id)
    if (open) return pickDoc(open.id)
    const inner = contentsDoc(layer.name, c, doc)
    const tab: DocTab = {
      id: ++lastTabId,
      root: inner,
      path: null,
      parked: { doc: inner, history: new History(HISTORY_LIMIT), view: null, layeredPath: null, cloneSource: null, cloneOffset: null },
      smart: { parent: tabId, contents: c },
    }
    const at = tabs.findIndex((x) => x.id === tabId) + 1
    tabs = [...tabs.slice(0, at), tab, ...tabs.slice(at)]
    parkDoc()
    showTab(tab)
  }

  /** The open contents inside a tab, the deepest first. */
  function smartInside(tab: DocTab): DocTab[] {
    return tabs.filter((x) => x.smart?.parent === tab.id).flatMap((x) => [...smartInside(x), x])
  }

  /** The picture a tab's contents came from, as it is now. */
  function smartParent(tab: DocTab): { tab: DocTab; doc: EditorDoc; history: History } | null {
    const parent = tabs.find((x) => x.id === tab.smart?.parent)
    if (!parent) return null
    return parent.id === tabId && doc ? { tab: parent, doc, history } : { tab: parent, doc: parent.parked.doc, history: parent.parked.history }
  }

  /** Undo in the picture leaves open contents behind what it shows: they are opened again from it. */
  function refreshSmart(tab: DocTab): void {
    // From the outside in: contents inside contents follow a parent that is behind itself.
    const up = tabs.find((x) => x.id === tab.smart?.parent)
    if (up?.smart && up.id !== tabId) refreshSmart(up)
    const parent = smartParent(tab)
    if (!tab.smart || !parent || tab.parked.doc.dirty) return
    const now = instances(parent.doc.layers, tab.smart.contents.id)[0]?.smart?.contents
    if (!now || now === tab.smart.contents) return
    const inner = contentsDoc(tab.root.name, now, parent.doc)
    tab.root = inner
    tab.smart.contents = now
    tab.parked = { ...tab.parked, doc: inner, history: new History(HISTORY_LIMIT), cloneSource: null, cloneOffset: null }
  }

  /**
   * Changed contents go back into the picture they came from, as one step
   * there: every smart object showing them is drawn again. Contents inside
   * contents that are not on screen go on out; with `all`, the rest too.
   */
  async function flushSmart(tab: DocTab, all = false): Promise<void> {
    const parent = smartParent(tab)
    const smart = tab.smart
    if (!smart || !parent) return
    const inner = tab.id === tabId && doc ? doc : tab.parked.doc
    if (instances(parent.doc.layers, smart.contents.id).length === 0) return toast(t('editor.smart.gone'))
    // Contents never change in place, and this document goes on being edited: copies.
    const layers = inner.layers.map((l) => l.clone(l.name))
    inner.dirty = false
    const mine = !busy
    if (mine) busy = t('editor.smart.updating')
    try {
      const picture = await compositeComplete(layers, inner.width, inner.height, runnersOf(inner))
      const contents = makeContents(layers, inner.width, inner.height, picture, smart.contents.id)
      const to = smartParent(tab) ?? parent
      smart.contents = contents
      to.history.label = t('editor.smart.editContents')
      ops.replaceContents(to.doc, to.history, contents)
      stepDone()
      if (to.tab.smart && (all || to.tab.id !== tabId)) await flushSmart(to.tab, all)
    } catch (e) {
      inner.dirty = true
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      if (mine) busy = null
    }
  }

  /** Ctrl+S: a picture goes to its file, contents go into their picture. */
  async function saveDoc(): Promise<void> {
    const tab = tabs.find((x) => x.id === tabId)
    if (!tab?.smart) return save()
    if (busy) return
    commitPending()
    if (unsaved(tab)) await flushSmart(tab, true)
  }

  /** Save as and Save with layers of contents: the picture gets them too. */
  async function saveOut(fn: () => Promise<void>): Promise<void> {
    if (tabs.find((x) => x.id === tabId)?.smart) await saveDoc()
    await fn()
  }

  /** Layer › Rasterize, Text to Layer: the smart object or the text becomes a plain picture. */
  function rasterize(): void {
    // A text being typed goes in first: it is the layer that becomes a picture.
    commitPending()
    const l = doc?.layer
    if (!doc || !l || (l.kind !== 'smart' && l.kind !== 'text')) return
    history.label = t(l.kind === 'text' ? 'editor.text.toLayer' : 'editor.smart.rasterize')
    ops.rasterizeLayer(doc, history, l)
    stepDone()
  }

  function newDocument(): void {
    dialog = null
    const w = Math.max(1, Math.min(30000, Math.round(dlgWidth)))
    const h = Math.max(1, Math.min(30000, Math.round(dlgHeight)))
    const d = new EditorDoc(untitledName(), w, h)
    const bg = new Layer(t('editor.background'), w, h)
    if (dlgBackground !== 'transparent') {
      bg.ctx.fillStyle = dlgBackground === 'white' ? '#ffffff' : hex(secondary)
      bg.ctx.fillRect(0, 0, w, h)
    }
    d.layers = [bg]
    d.active = 0
    openDoc(d)
  }

  async function loadImageFile(path: string, ext: string): Promise<Picture> {
    let src = path
    if (!WEB_DECODES.has(ext.toLowerCase())) src = (await ipc.editorDecode(path)).path
    return loadPicture(ipc.fileUrl(src))
  }

  function stem(name: string): string {
    return name.replace(/\.[^.]+$/, '')
  }

  let intake: Promise<void> = Promise.resolve()

  /**
   * Files in, one batch after another. Dropped or pasted, the first one opens
   * a document when there is none and the rest become layers; with `own` each
   * is a document of its own. A project always is.
   */
  function add(files: FileInfo[], own = false): Promise<void> {
    intake = intake.then(() => addNow(files, own)).catch((e) => toast(errorText(ipc.asMoryError(e))))
    return intake
  }

  async function addNow(files: FileInfo[], own: boolean): Promise<void> {
    for (const info of files) {
      // A job is about the document on screen: it must not get a new layer, or make way, meanwhile.
      while (busy) await new Promise((done) => setTimeout(done, 60))
      if (info.ext.toLowerCase() === PROJECT_EXT) {
        await openProject(info.path)
        continue
      }
      if (info.ext.toLowerCase() === 'psd' || info.ext.toLowerCase() === 'psb') {
        await openPsd(info.path, own)
        continue
      }
      if (info.kind !== 'image' && info.kind !== 'animated') {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      busy = t('editor.opening')
      try {
        const img = await loadImageFile(info.path, info.ext)
        const { w, h } = pictureSize(img)
        if (own || !doc) {
          const d = new EditorDoc(stem(info.name), w, h, info.path)
          const l = new Layer(t('editor.background'), w, h)
          l.ctx.drawImage(img, 0, 0)
          dropPicture(img)
          d.layers = [l]
          d.active = 0
          openDoc(d, info.path)
        } else {
          const same = lastCopy && lastCopy.width === w && lastCopy.height === h && lastCopy.docWidth === doc.width && lastCopy.docHeight === doc.height
          const x = same ? lastCopy!.x : Math.round((doc.width - w) / 2)
          const y = same ? lastCopy!.y : Math.round((doc.height - h) / 2)
          const l = new Layer(stem(info.name), w, h, x, y)
          l.ctx.drawImage(img, 0, 0)
          dropPicture(img)
          // A pasted or dropped picture drops the selection (author, 2026-11-05).
          commitPending()
          history.label = t('editor.history.addPicture')
          ops.addLayer(doc, history, l, undefined, null)
          stepDone()
        }
      } catch (e) {
        toast(errorText(ipc.asMoryError(e)))
      } finally {
        busy = null
      }
    }
  }

  async function openFile(): Promise<void> {
    const picked = await openDialog({
      multiple: true,
      filters: [
        { name: t('editor.filesAll'), extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'tif', 'tiff', 'tga', 'ico', 'avif', 'heic', 'qoi', 'dds', 'hdr', 'psd', 'psb', PROJECT_EXT] },
      ],
    })
    if (!picked || picked.length === 0) return
    try {
      await add(await ipc.probeFiles(picked), true)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** Layers from a manifest and its PNGs (a project or a PSD), bottom first. */
  async function loadLayers(m: ProjectManifest, files: string[]): Promise<Layer[]> {
    let fileIndex = 0
    // Smart object contents by the id the project gave them: copies share one
    // (only the first copy carries the layers); each gets a fresh id here.
    const contentsById = new Map<number, SmartContents>()
    async function loadTree(nodes: ProjectLayer[]): Promise<Layer[]> {
      const layers: Layer[] = []
      for (const meta of nodes) {
      const img = await loadPicture(ipc.fileUrl(files[fileIndex++]!))
      const size = pictureSize(img)
      const l = new Layer(meta.name, size.w, size.h, meta.x, meta.y)
      l.ctx.drawImage(img, 0, 0)
      dropPicture(img)
      if (meta.mask) {
        const maskImage = await loadPicture(ipc.fileUrl(files[fileIndex++]!))
        const m = pictureSize(maskImage)
        l.mask = newCanvas(m.w, m.h)
        ctx2d(l.mask).drawImage(maskImage, 0, 0)
        dropPicture(maskImage)
      }
      l.visible = meta.visible
      l.opacity = meta.opacity
      l.blend = (BLENDS as string[]).includes(meta.blend) ? (meta.blend as Blend) : 'normal'
      l.locked = meta.locked
      if (meta.kind) l.kind = meta.kind as Layer['kind']
      const params = meta.params ?? {}
      if (l.kind === 'fill' && typeof params.fillColor === 'string') l.fillColor = params.fillColor
      if ((l.kind === 'modifier' || l.kind === 'effect') && typeof params.filterKind === 'string') {
        l.filterKind = params.filterKind
        l.filterParams = (params.filterParams as Record<string, number | boolean | string>) ?? {}
      }
      if ((l.kind === 'gradient' || l.kind === 'gradientMap') && params.gradient && typeof params.style === 'string') {
        const { baked: _baked, ...value } = params
        l.gradientValue = value as unknown as GradientValue
      }
      l.baked = params.baked === true && (l.kind === 'modifier' || l.kind === 'effect' || l.kind === 'gradientMap')
      l.style = readStyle(params.style)
      const children = await loadTree(meta.children ?? [])
      if (l.kind === 'smart') {
        const id = Number(params.smartId)
        const w = Math.round(Number(params.width))
        const h = Math.round(Number(params.height))
        let contents = contentsById.get(id)
        if (!contents && children.length > 0 && w > 0 && h > 0) {
          contents = makeContents(children, w, h, await compositeComplete(children, w, h, runnersOf(null)))
          contentsById.set(id, contents)
        }
        const q = params.quad
        const quad = Array.isArray(q) && q.length === 4 && q.every((p) => Number.isFinite(p?.x) && Number.isFinite(p?.y)) ? (q.map((p) => ({ x: Number(p.x), y: Number(p.y) })) as Quad) : null
        if (contents) l.smart = { contents, quad: quad ?? boxQuad(l.width, l.height) }
        else l.kind = 'raster'
      } else if (l.kind === 'text') {
        // The saved pixels stay as they are; the words come back for editing.
        l.text = readTextPlacement(params)
        if (!l.text) l.kind = 'raster'
      } else l.children = children
      layers.push(l)
      }
      return layers
    }
    return loadTree(m.layers)
  }

  async function openProject(path: string): Promise<void> {
    busy = t('editor.opening')
    try {
      const opened = await ipc.editorOpenProject(path)
      const m = opened.manifest
      const d = new EditorDoc(stem(path.split(/[\\/]/).pop() ?? 'project'), m.width, m.height, null)
      d.color = m.color ?? null
      if (m.light && Number.isFinite(m.light.angle) && Number.isFinite(m.light.altitude)) d.light = { angle: m.light.angle, altitude: m.light.altitude }
      d.layers = await loadLayers(m, opened.layers)
      d.active = d.layers.length - 1
      openDoc(d, path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  /** A PSD opens as a document; dropped onto an open one (not `own`), its layers go on top of the active layer. */
  async function openPsd(path: string, own: boolean): Promise<void> {
    busy = t('editor.opening')
    const id = ipc.newJobId('editor')
    jobId = id
    try {
      const r = await ipc.editorOpenPsd(id, path)
      const layers = await loadLayers(r.manifest, r.layers)
      if (layers.length === 0) {
        toast(t('editor.psdEmpty'))
        return
      }
      const name = stem(path.split(/[\\/]/).pop() ?? 'psd')
      if (own || !doc) {
        const d = new EditorDoc(name, r.manifest.width, r.manifest.height, path)
        d.color = r.manifest.color ?? null
        d.layers = layers
        d.active = layers.length - 1
        openDoc(d, path)
      } else {
        const d = doc
        history.label = t('editor.history.addPicture')
        ops.docEdit(d, history, () => {
          d.layers.splice(d.active + 1, 0, ...layers)
          d.active += layers.length
        })
        stepDone()
      }
      const n = r.notes
      if (n.usedComposite) toast(t('editor.psdComposite'))
      else {
        const lines = [
          n.effectsBaked > 0 ? t('editor.psdEffects', { count: n.effectsBaked }) : '',
          n.flattenedGroups > 0 ? t('editor.psdGroups', { count: n.flattenedGroups }) : '',
          n.skipped > 0 ? t('editor.psdSkipped', { count: n.skipped }) : '',
          n.unsupported.length > 0 ? t('editor.psdUnsupported', { list: n.unsupported.join(', ') }) : '',
        ].filter(Boolean)
        if (lines.length > 0) toast(lines.join(' · '))
      }
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') toast(errorText(err))
    } finally {
      if (jobId === id) jobId = null
      busy = null
    }
  }

  /** Where Save with layers last wrote (PSD, PSB or a project); asked again for a new document. */
  let layeredPath: string | null = null

  // ---- saving ------------------------------------------------------------------

  function canvasBlob(c: HTMLCanvasElement): Promise<Blob> {
    return new Promise((resolve, reject) => c.toBlob((b) => (b ? resolve(b) : reject(new Error('toBlob failed'))), 'image/png'))
  }

  async function stageCanvas(c: HTMLCanvasElement, name: string): Promise<string> {
    return ipc.editorPutPng(await canvasBlob(c), name)
  }

  /** Adapter used by the compositor for asynchronous Rust effects. */
  const runEffect: EffectRunner = async (input, filter, signal) => {
    // Raw RGBA both ways (D-062): a PNG encode and decode per preview cost more
    // than most filters themselves.
    const image = (input.getContext('2d', { willReadFrequently: true }) ?? ctx2d(input)).getImageData(0, 0, input.width, input.height)
    const jobId = ipc.newJobId('editor')
    const cancel = () => void ipc.cancelJob(jobId).catch(() => {})
    signal?.addEventListener('abort', cancel, { once: true })
    try {
      const pixels = await ipc.editorFilterRaw(jobId, image, filter)
      const c = newCanvas(input.width, input.height)
      ctx2d(c).putImageData(new ImageData(pixels, input.width, input.height), 0, 0)
      return c
    } finally {
      signal?.removeEventListener('abort', cancel)
    }
  }

  /** Layer styles (D-093): Rust draws one styled layer over a region of what is beneath it. */
  const runStyle: StyleRunner = async (req, signal) => {
    const jobId = ipc.newJobId('editor')
    const cancel = () => void ipc.cancelJob(jobId).catch(() => {})
    signal?.addEventListener('abort', cancel, { once: true })
    try {
      return await ipc.editorStyleRaw(jobId, req)
    } finally {
      signal?.removeEventListener('abort', cancel)
    }
  }

  /** What the exact compositor runs effects and styles with, under `d`'s global light. */
  function runnersOf(d: EditorDoc | null): Runners {
    return { effect: runEffect, style: runStyle, light: d ? $state.snapshot(d.light) : undefined }
  }

  async function completePicture(): Promise<HTMLCanvasElement> {
    if (!doc) throw new Error('No document')
    return compositeComplete(doc.layers, doc.width, doc.height, runnersOf(doc))
  }

  async function mergePickedExact(): Promise<void> {
    if (!doc || busy) return
    const selected = doc.pickedLayers().filter((l) => l.kind !== 'group')
    if (selected.length < 2) return
    busy = t('editor.context.merge')
    try {
      const canvas = await compositeComplete(selected, doc.width, doc.height, runnersOf(doc))
      const bottom = selected[0]!
      const merged = new Layer(bottom.name, doc.width, doc.height)
      merged.ctx.drawImage(canvas, 0, 0)
      history.label = t('editor.context.merge')
      ops.docEdit(doc, history, () => {
        const chosen = new Set(selected.map((l) => l.id))
        const remove = (nodes: Layer[]): void => { for (const l of [...nodes]) { if (chosen.has(l.id)) nodes.splice(nodes.indexOf(l), 1); else if (l.kind === 'group') remove(l.children) } }
        const siblings = doc!.siblings(bottom)
        const at = siblings.indexOf(bottom)
        remove(doc!.layers)
        siblings.splice(Math.max(0, at), 0, merged)
        doc!.activeId = merged.id
        doc!.picked = [merged.id]
      })
      stepDone()
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally { busy = null }
  }

  async function save(): Promise<void> {
    if (!doc || busy) return
    busy = t('editor.saving')
    try {
      const staged = await stageCanvas(toSrgb(await completePicture(), doc.color), doc.name)
      const args = { staged, source: doc.source, tool: 'editor' as const, width: doc.width, height: doc.height, overwrite: false }
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await confirm(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      doc.dirty = false
      toastSaved(outcome.path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  async function saveAs(): Promise<void> {
    if (!doc || busy) return
    const defaultPath = `${doc.name}.png`
    const dest = await keep(() =>
      saveDialog({
        defaultPath,
        filters: [
          ...SAVE_FORMATS.map((f) => ({ name: f.toUpperCase(), extensions: f === 'jpg' ? ['jpg', 'jpeg'] : f === 'tiff' ? ['tiff', 'tif'] : [f] })),
          { name: 'PSD', extensions: ['psd'] },
          { name: 'PSB', extensions: ['psb'] },
          { name: t('editor.project'), extensions: [PROJECT_EXT] },
        ],
      }),
    )
    if (!dest) return
    const ext = dest.split('.').pop()?.toLowerCase() ?? 'png'
    if (ext === PROJECT_EXT) return saveProject(dest)
    if (ext === 'psd' || ext === 'psb') return savePsd(dest)
    busy = t('editor.saving')
    try {
      const staged = await stageCanvas(toSrgb(await completePicture(), doc.color), doc.name)
      let file = staged
      const format = (ext === 'jpeg' ? 'jpg' : ext === 'tif' ? 'tiff' : ext) as (typeof SAVE_FORMATS)[number]
      if (!SAVE_FORMATS.includes(format)) throw new Error(t('editor.badFormat', { ext }))
      if (format !== 'png') {
        const r = await ipc.editorExport(staged, format, 92, hex(secondary))
        file = r.path
      }
      const path = await ipc.saveResultTo(file, dest)
      doc.dirty = false
      savedAs(path)
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  /**
   * Every layer as a PNG in staging plus the manifest: what a project and a
   * PSD are written from. A project keeps a smart object's contents as its
   * children (once per contents, on the first copy); a PSD gets its picture.
   */
  async function stageLayers(d: EditorDoc, psd = false): Promise<{ manifest: ProjectManifest; files: string[]; masks: Array<string | null> }> {
    const files: string[] = []
    const masks: Array<string | null> = []
    const layers: ProjectLayer[] = []
    const written = new Set<number>()
    async function stageTree(nodes: Layer[]): Promise<ProjectLayer[]> {
      const result: ProjectLayer[] = []
      for (const l of nodes) {
      // PSD keeps no layer styles here (D-093): the layer goes with its effects baked in.
      const bake = psd && styleable(l) && styleActive(l.style)
      if (bake) {
        const probe = l.clone(l.name)
        probe.blend = 'normal'
        probe.opacity = 1
        probe.visible = true
        files.push(await stageCanvas(await compositeComplete([probe], d.width, d.height, runnersOf(d)), `layer-${l.id}`))
        masks.push(null)
        result.push({ name: l.name, visible: l.visible, opacity: l.opacity, blend: l.blend, x: 0, y: 0, locked: l.locked, file: '', kind: 'raster', params: {}, children: [] })
        continue
      }
      files.push(await stageCanvas(l.canvas, `layer-${l.id}`))
      masks.push(l.mask ? await stageCanvas(l.mask, `mask-${l.id}`) : null)
      const smart = psd ? null : l.smart
      const first = smart !== null && !written.has(smart.contents.id)
      if (smart) written.add(smart.contents.id)
      const children = smart ? (first ? await stageTree(smart.contents.layers) : []) : await stageTree(l.children)
      result.push({
        name: l.name,
        visible: l.visible,
        opacity: l.opacity,
        blend: l.blend,
        x: l.x,
        y: l.y,
        locked: l.locked,
        file: '',
        // PSD keeps a text as its pixels (D-105); the project keeps the words.
        kind: (l.kind === 'smart' && !smart) || (l.kind === 'text' && psd) ? 'raster' : l.kind,
        params: {
          ...(smart ? { smartId: smart.contents.id, width: smart.contents.width, height: smart.contents.height, quad: smart.quad } : {}),
          ...(l.kind === 'fill' ? { fillColor: l.fillColor } : l.kind === 'gradient' || l.kind === 'gradientMap' ? { ...($state.snapshot(l.gradientValue) ?? {}) } : l.kind === 'modifier' || l.kind === 'effect' ? { filterKind: l.filterKind, filterParams: $state.snapshot(l.filterParams) } : {}),
          ...(l.baked ? { baked: true } : {}),
          ...(!psd && l.text ? textParams(l.text) : {}),
          ...(!psd && l.style ? { style: $state.snapshot(l.style) } : {}),
        },
        children,
      })
      }
      return result
    }
    layers.push(...(await stageTree(d.layers)))
    return { manifest: { version: 2, width: d.width, height: d.height, layers, color: d.color, light: $state.snapshot(d.light) }, files, masks }
  }

  /** A layered PSD or PSB: groups, gradient maps, adjustments, fills and masks as Photoshop's own (Rust maps them). */
  async function savePsd(dest: string): Promise<void> {
    if (!doc || busy) return
    busy = t('editor.saving')
    const id = ipc.newJobId('editor')
    jobId = id
    try {
      const staged = await stageLayers(doc, true)
      const merged = await stageCanvas(await completePicture(), `${doc.name}-merged`)
      const empty = staged.files.length === 0
      const manifest = empty ? { ...staged.manifest, layers: [{ name: doc.name, visible: true, opacity: 1, blend: 'normal' as Blend, x: 0, y: 0, locked: false, file: '', kind: 'raster', params: {}, children: [] }] } : staged.manifest
      const saved = await ipc.editorSavePsd(id, dest, manifest, empty ? [merged] : staged.files, empty ? [null] : staged.masks, merged)
      if (saved.skipped > 0) toast(t('editor.psdExportSkipped', { count: saved.skipped }))
      doc.dirty = false
      savedAs(dest)
      toastSaved(dest)
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') toast(errorText(err))
    } finally {
      if (jobId === id) jobId = null
      busy = null
    }
  }

  /**
   * Save with layers (author, 3.0.8: "exporting as layers goes to PSD or
   * PSB"): Photoshop's formats first, the editor's own project last for what
   * PSD cannot hold (filter layers). Once saved, Ctrl+Alt+S writes there again.
   */
  async function saveLayers(): Promise<void> {
    if (!doc || busy) return
    const known = layeredPath && /\.(psd|psb|mtproj)$/i.test(layeredPath) ? layeredPath : null
    const fromPsd = doc.source && /\.ps[db]$/i.test(doc.source) ? doc.source : null
    const defaultPath = fromPsd ?? `${doc.name}.psd`
    const path =
      known ??
      (await keep(() =>
        saveDialog({
          defaultPath,
          filters: [
            { name: 'PSD', extensions: ['psd'] },
            { name: 'PSB', extensions: ['psb'] },
            { name: t('editor.project'), extensions: [PROJECT_EXT] },
          ],
        }),
      ))
    if (!path) return
    layeredPath = path
    if (path.toLowerCase().endsWith('.' + PROJECT_EXT)) return saveProject(path)
    return savePsd(path)
  }

  async function saveProject(dest: string): Promise<void> {
    if (!doc || busy) return
    busy = t('editor.saving')
    try {
      const { manifest, files, masks } = await stageLayers(doc)
      await ipc.editorSaveProject(dest, manifest, files, masks)
      doc.dirty = false
      savedAs(dest)
      toastSaved(dest)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = null
    }
  }

  // ---- clipboard ---------------------------------------------------------------

  /** Pixels of a layer (or of the whole picture) inside the selection, cropped to it. */
  function cutOut(source: { canvas: HTMLCanvasElement; x: number; y: number }): { canvas: HTMLCanvasElement; rect: Rect } | null {
    if (!doc) return null
    const sel = doc.selection
    const rect = sel ? maskBounds(sel) : doc.bounds()
    if (!rect) return null
    const c = newCanvas(rect.width, rect.height)
    const g = ctx2d(c)
    g.drawImage(source.canvas, source.x - rect.x, source.y - rect.y)
    const clip = selectionClip()
    if (clip) {
      g.globalCompositeOperation = 'destination-in'
      g.drawImage(clip, -rect.x, -rect.y)
    }
    return { canvas: c, rect }
  }

  /** The middle of a free-transform box as it stands now. */
  function xformCenter(state: TransformState): { x: number; y: number } {
    if (state.quad) {
      const q = state.quad
      return { x: (q[0].x + q[1].x + q[2].x + q[3].x) / 4, y: (q[0].y + q[1].y + q[2].y + q[3].y) / 4 }
    }
    const b = state.box
    return applyAffine(state.m, { x: b.x + b.width / 2, y: b.y + b.height / 2 })
  }

  /**
   * What the pointer shows while a box is worked (author, 3.0.7: "the degree
   * changes, and the degree of the change is written next to it"): a
   * distorted corner's angle and how far it moved from where the drag began;
   * a distorted side, how far it tilted; a turn, how far it turned.
   */
  function xformDegrees(start: TransformState, now: TransformState, handle: Handle): string | null {
    const signed = (v: number) => `${v >= 0 ? '+' : '−'}${Math.abs(v).toFixed(1)}°`
    const before = corners(start)
    const after = corners(now)
    if (handle === 'rotate') {
      const a0 = Math.atan2(before[1].y - before[0].y, before[1].x - before[0].x)
      const a1 = Math.atan2(after[1].y - after[0].y, after[1].x - after[0].x)
      let d = ((a1 - a0) * 180) / Math.PI
      d = ((d + 540) % 360) - 180
      return signed(d)
    }
    if (!now.quad) return null
    const corner = cornerIndex(handle)
    if (corner >= 0) {
      const angle = cornerAngle(after, corner)
      return `${angle.toFixed(1)}°  ${signed(angle - cornerAngle(before, corner))}`
    }
    const side = ['n', 'e', 's', 'w'].indexOf(handle)
    if (side < 0) return null
    const tilt = (q: typeof after) => Math.atan2(q[(side + 1) % 4]!.y - q[side]!.y, q[(side + 1) % 4]!.x - q[side]!.x)
    let d = ((tilt(after) - tilt(before)) * 180) / Math.PI
    d = ((d + 540) % 360) - 180
    return signed(d)
  }

  /** A small dark plate with white text, for readouts next to the pointer. */
  function drawLabel(ctx: CanvasRenderingContext2D, text: string, x: number, y: number): void {
    ctx.save()
    ctx.font = '11px Tahoma, sans-serif'
    const w = Math.ceil(ctx.measureText(text).width) + 10
    // Near the right or bottom edge it goes to the other side of the pointer.
    const right = ctx.canvas.clientWidth || ctx.canvas.width
    const bottom = ctx.canvas.clientHeight || ctx.canvas.height
    if (x + w > right - 4) x -= w + 36
    if (y + 18 > bottom - 4) y -= 18 + 44
    ctx.fillStyle = 'rgba(20, 18, 16, 0.85)'
    ctx.fillRect(Math.round(x), Math.round(y), w, 18)
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.25)'
    ctx.strokeRect(Math.round(x) + 0.5, Math.round(y) + 0.5, w - 1, 17)
    ctx.fillStyle = '#fff'
    ctx.textBaseline = 'middle'
    ctx.fillText(text, Math.round(x) + 5, Math.round(y) + 9.5)
    ctx.restore()
  }

  /**
   * The pixels a free transform holds, as they look now, cropped to the canvas:
   * drawn the way commitTransformNow draws them into the layer.
   */
  function transformedPiece(x: NonNullable<typeof xform>): { canvas: HTMLCanvasElement; rect: Rect } | null {
    if (!doc || x.gradient) return null
    const b = transformedBounds(x.state)
    const x0 = Math.max(0, b.x)
    const y0 = Math.max(0, b.y)
    const x1 = Math.min(doc.width, b.x + b.width)
    const y1 = Math.min(doc.height, b.y + b.height)
    if (x1 <= x0 || y1 <= y0) return null
    const rect = { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
    if (x.state.quad) {
      const warped = warpCanvas(x.source, x.state.box, x.state.quad, rect)
      return warped ? { canvas: warped, rect } : null
    }
    const c = newCanvas(rect.width, rect.height)
    const g = ctx2d(c)
    const m = x.state.m
    g.setTransform(m.a, m.b, m.c, m.d, m.e - rect.x, m.f - rect.y)
    g.imageSmoothingQuality = 'high'
    g.drawImage(x.source, x.state.box.x, x.state.box.y)
    return { canvas: c, rect }
  }

  function copy(merged: boolean): Promise<void> {
    return keep(() => copyNow(merged))
  }

  async function copyNow(merged: boolean): Promise<void> {
    if (!doc) return
    // The merged picture has no free transform in it until it is applied.
    if (merged) commitPending()
    const l = doc.layer
    // Mid free transform Ctrl+C takes the piece where it is now, not where it
    // was before Ctrl+T, and the transform stays open (author, 2026-11-11).
    const piece = !merged && xform && xform.layer === l ? transformedPiece(xform) : null
    const src = merged ? { canvas: toSrgb(await completePicture(), doc.color), x: 0, y: 0 } : l ? { canvas: l.canvas, x: l.x, y: l.y } : null
    if (!src) return
    const cut = piece ?? cutOut(src)
    if (!cut) return
    try {
      const path = await stageCanvas(cut.canvas, `${doc.name}_copy`)
      await ipc.copyImageToClipboard(path)
      lastCopy = { ...cut.rect, docWidth: doc.width, docHeight: doc.height }
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** Edit › Paste: the same as Ctrl+V, which the app handles and delivers through onFiles. */
  async function pasteFromMenu(): Promise<void> {
    try {
      const paths = await ipc.pasteFromClipboard()
      if (paths.length === 0) toast(t('files.pasteEmpty'))
      else await add(await ipc.probeFiles(paths))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function cut(): Promise<void> {
    // Cutting takes the pixels out of the layer, so the transform goes in first.
    commitPending()
    await copy(false)
    clearPixels()
  }

  /**
   * A free transform shows its pixels before they are in the layer: anything
   * that copies, merges or removes layers places it first, so a duplicate is
   * the layer as it looks, not as it was before Ctrl+T.
   */
  function commitPending(): void {
    if (xform) commitTransform()
    if (textEdit) commitText()
  }

  function layerViaCopy(): void {
    commitPending()
    const l = doc?.layer
    if (!doc || !l) return
    if (!doc.selection) {
      ops.addLayer(doc, history, l.clone(t('editor.copyOf', { name: l.name })))
    } else {
      const c = cutOut({ canvas: l.canvas, x: l.x, y: l.y })
      if (!c) return
      const n = new Layer(ops.uniqueName(doc, t('editor.layer')), c.rect.width, c.rect.height, c.rect.x, c.rect.y)
      n.ctx.drawImage(c.canvas, 0, 0)
      ops.addLayer(doc, history, n)
    }
    stepDone()
  }

  // ---- edits ---------------------------------------------------------------------

  // Image > Delete color (author, mory3): pick a colour on the picture, then a
  // tolerance decides how many of its shades leave the active layer. The
  // result is shown live in place of the layer until Apply.
  let delColor = $state<Rgb | null>(null)
  let delTolerance = $state(32)
  let delLayer: Layer | null = null
  let delSource: ImageData | null = null
  let delFrame = 0

  function startDeleteColor(): void {
    menu = null
    if (!doc || !paintable()) return
    deletePicking = true
    toast(t('editor.deleteColor.pick'))
  }

  /** The colour under `p` on the active layer (the picture's where the layer is empty). */
  function pickDeleteColor(p: { x: number; y: number }): void {
    const l = doc?.layer
    if (!doc || !l) return
    const lx = Math.floor(p.x - l.x)
    const ly = Math.floor(p.y - l.y)
    let c: Rgb | null = null
    if (lx >= 0 && ly >= 0 && lx < l.width && ly < l.height) {
      const d = l.ctx.getImageData(lx, ly, 1, 1).data
      if (d[3]! > 0) c = [d[0]!, d[1]!, d[2]!]
    }
    c ??= sample(p)
    if (!c) return
    if (delLayer !== l || !delSource) {
      delLayer = l
      delSource = l.ctx.getImageData(0, 0, l.width, l.height)
    }
    delColor = c
    deletePicking = false
    dialog = 'deleteColor'
    previewDeleteColor()
  }

  function previewDeleteColor(): void {
    cancelAnimationFrame(delFrame)
    delFrame = requestAnimationFrame(() => {
      const l = delLayer
      const src = delSource
      if (!doc || !l || !src || !delColor || dialog !== 'deleteColor') return
      let c = delOut && delOut.width === src.width && delOut.height === src.height ? delOut : (delOut = newCanvas(src.width, src.height))
      if (!deleteColorInto(c, l.canvas, delColor, delTolerance, delSelection(l))) {
        const img = new ImageData(new Uint8ClampedArray(src.data), src.width, src.height)
        deleteColor(img, l.x, l.y, delColor, delTolerance, doc.selection)
        c = newCanvas(src.width, src.height)
        ctx2d(c).putImageData(img, 0, 0)
      }
      filterPreview = { layer: l, canvas: c, x: l.x, y: l.y, key: 'deleteColor', exact: true }
      requestRender()
    })
  }

  let delOut: HTMLCanvasElement | null = null

  /** The selection over the layer's own pixels (its alpha), or null. */
  function delSelection(l: Layer): HTMLCanvasElement | null {
    const clip = selectionClip()
    if (!clip) return null
    const c = newCanvas(l.width, l.height)
    ctx2d(c).drawImage(clip, -l.x, -l.y)
    return c
  }

  function closeDeleteColor(): void {
    cancelAnimationFrame(delFrame)
    delLayer = null
    delSource = null
    deletePicking = false
    filterPreview = null
    if (dialog === 'deleteColor') dialog = null
    requestRender()
  }

  function applyDeleteColor(): void {
    const l = delLayer
    const src = delSource
    const color = delColor
    cancelAnimationFrame(delFrame)
    if (!doc || !l || !src || !color) return closeDeleteColor()
    // The preview is the result: the same pixels go into the layer.
    let shown: HTMLCanvasElement | null = filterPreview?.layer === l ? filterPreview.canvas : null
    if (!shown) {
      shown = newCanvas(src.width, src.height)
      if (!deleteColorInto(shown, l.canvas, color, delTolerance, delSelection(l))) {
        const img = new ImageData(new Uint8ClampedArray(src.data), src.width, src.height)
        deleteColor(img, l.x, l.y, color, delTolerance, doc.selection)
        ctx2d(shown).putImageData(img, 0, 0)
      }
    }
    const result = shown
    history.label = t('editor.deleteColor.step')
    ops.pixelEdit(doc, history, l, () => {
      l.ctx.save()
      l.ctx.globalCompositeOperation = 'copy'
      l.ctx.drawImage(result, 0, 0)
      l.ctx.restore()
    })
    delOut = null
    closeDeleteColor()
    stepDone()
  }

  // Image > Replace color (author, 2.7.9): picked like Delete color, its shades
  // within the tolerance become shades of another colour (core/replacecolor.ts).
  let repFrom = $state<Rgb | null>(null)
  let repTo = $state<Rgb>([0, 0, 0])
  let repTolerance = $state(32)
  let repShades = $state(100)
  let repLayer: Layer | null = null
  let replacer: ColorReplacer | null = null
  let repFrame = 0

  function startReplaceColor(): void {
    menu = null
    if (!doc || !paintable()) return
    repTo = [...primary]
    replacePicking = true
    toast(t('editor.replaceColor.pick'))
  }

  function pickReplaceColor(p: { x: number; y: number }): void {
    const l = doc?.layer
    if (!doc || !l) return
    const lx = Math.floor(p.x - l.x)
    const ly = Math.floor(p.y - l.y)
    let c: Rgb | null = null
    if (lx >= 0 && ly >= 0 && lx < l.width && ly < l.height) {
      const d = l.ctx.getImageData(lx, ly, 1, 1).data
      if (d[3]! > 0) c = [d[0]!, d[1]!, d[2]!]
    }
    c ??= sample(p)
    if (!c) return
    if (repLayer !== l || !replacer) {
      repLayer = l
      replacer = new ColorReplacer(l.ctx.getImageData(0, 0, l.width, l.height), l.x, l.y)
    }
    repFrom = c
    replacePicking = false
    dialog = 'replaceColor'
  }

  /** The layer with the colour replaced, as the dialog stands. */
  function replacedCanvas(): HTMLCanvasElement | null {
    const l = repLayer
    if (!doc || !l || !replacer || !repFrom) return null
    const { image } = replacer.render({ from: repFrom, to: repTo, tolerance: repTolerance, shades: repShades / 100, selection: doc.selection })
    const c = newCanvas(image.width, image.height)
    ctx2d(c).putImageData(image, 0, 0)
    return c
  }

  // Live: every change of the colours or sliders redraws the layer in place.
  $effect(() => {
    if (dialog !== 'replaceColor') return
    void [repFrom, repTo[0], repTo[1], repTo[2], repTolerance, repShades]
    cancelAnimationFrame(repFrame)
    repFrame = requestAnimationFrame(() => {
      const l = repLayer
      const c = dialog === 'replaceColor' ? replacedCanvas() : null
      if (!l || !c) return
      filterPreview = { layer: l, canvas: c, x: l.x, y: l.y, key: 'replaceColor', exact: true }
      requestRender()
    })
  })

  function closeReplaceColor(): void {
    cancelAnimationFrame(repFrame)
    repLayer = null
    replacer = null
    replacePicking = false
    filterPreview = null
    if (dialog === 'replaceColor') dialog = null
    requestRender()
  }

  function applyReplaceColor(): void {
    const l = repLayer
    cancelAnimationFrame(repFrame)
    if (!doc || !l) return closeReplaceColor()
    const result = filterPreview?.layer === l && filterPreview.key === 'replaceColor' ? filterPreview.canvas : replacedCanvas()
    if (!result) return closeReplaceColor()
    history.label = t('editor.replaceColor.step')
    ops.pixelEdit(doc, history, l, () => {
      l.ctx.save()
      l.ctx.globalCompositeOperation = 'copy'
      l.ctx.drawImage(result, 0, 0)
      l.ctx.restore()
    })
    closeReplaceColor()
    stepDone()
  }

  // Image > Recolor: the layer's colour groups each get a colour or a gradient
  // (core/recolor.ts). Live on the layer like Replace color.
  let recolorer = $state.raw<Recolorer | null>(null)
  let recGroups = $state.raw<RecolorGroup[]>([])
  let recTargets = $state.raw<(RecolorTarget | null)[]>([])
  let recCount = $state(2)
  let recShades = $state(100)
  let recKeep = $state(true)
  let recSelected = $state(0)
  let recFocus = $state<number | null>(null)
  let recLayer: Layer | null = null
  let recFrame = 0

  const recOptions = () => ({ targets: recTargets, shades: recShades / 100, keepPalette: recKeep })

  function startRecolor(): void {
    menu = null
    const l = paintable()
    if (!doc || !l) return
    const engine = new Recolorer(l.ctx.getImageData(0, 0, l.width, l.height), l.x, l.y, doc.selection)
    if (engine.colors === 0) return toast(t('editor.recolor.empty'))
    recolorer = engine
    recLayer = l
    recCount = engine.suggested
    recGroups = engine.groups(recCount)
    recTargets = recGroups.map(() => null)
    recSelected = 0
    recFocus = null
    recKeep = engine.exact
    dialog = 'recolor'
  }

  /** A new number of groups; a group that keeps its main colour keeps its target. */
  function setRecolorCount(count: number): void {
    if (!recolorer) return
    const was = new Map(recGroups.map((g, i) => [g.id, recTargets[i] ?? null]))
    const selectedId = recGroups[recSelected]?.id
    recCount = count
    recGroups = recolorer.groups(count)
    recTargets = recGroups.map((g) => was.get(g.id) ?? null)
    recSelected = Math.max(0, recGroups.findIndex((g) => g.id === selectedId))
    recFocus = null
  }

  function setRecolorTarget(group: number, target: RecolorTarget | null): void {
    recTargets = recTargets.map((v, i) => (i === group ? target : v))
  }

  function pickRecolorGroup(p: { x: number; y: number }): void {
    const l = recLayer
    if (!l || !recolorer) return
    const group = recolorer.groupAt(Math.floor(p.x - l.x), Math.floor(p.y - l.y))
    if (group >= 0) recSelected = group
  }

  function recoloredCanvas(focus: number | null): HTMLCanvasElement | null {
    if (!recolorer) return null
    const image = recolorer.render({ ...recOptions(), focus })
    const c = newCanvas(image.width, image.height)
    ctx2d(c).putImageData(image, 0, 0)
    return c
  }

  $effect(() => {
    if (dialog !== 'recolor') return
    const focus = recFocus
    void [recTargets, recGroups, recShades, recKeep]
    cancelAnimationFrame(recFrame)
    recFrame = requestAnimationFrame(() => {
      const l = recLayer
      const c = dialog === 'recolor' ? recoloredCanvas(focus) : null
      if (!l || !c) return
      filterPreview = { layer: l, canvas: c, x: l.x, y: l.y, key: 'recolor', exact: true }
      requestRender()
    })
  })

  function closeRecolor(): void {
    cancelAnimationFrame(recFrame)
    recolorer = null
    recLayer = null
    recGroups = []
    recTargets = []
    recFocus = null
    filterPreview = null
    if (dialog === 'recolor') dialog = null
    requestRender()
  }

  function applyRecolor(): void {
    const l = recLayer
    cancelAnimationFrame(recFrame)
    // Rendered anew: the preview may be fading all groups but the hovered one.
    const result = recoloredCanvas(null)
    if (!doc || !l || !result || !recTargets.some(Boolean)) return closeRecolor()
    history.label = t('editor.recolor.step')
    ops.pixelEdit(doc, history, l, () => {
      l.ctx.save()
      l.ctx.globalCompositeOperation = 'copy'
      l.ctx.drawImage(result, 0, 0)
      l.ctx.restore()
    })
    closeRecolor()
    stepDone()
  }

  // Filter > Camera Raw (core/cameraraw.ts): an effect layer. While it is edited
  // the panel replaces Color and Layers, and the view stays free: drag to pan,
  // the wheel, Alt+wheel, Space and the View menu all work.
  interface RawState {
    values: RawValues
    curves: RawCurves
    off: ReadonlySet<RawSectionId>
  }
  let rawValues = $state.raw<RawValues>({})
  let rawCurves = $state.raw<RawCurves>(linearCurves())
  let rawOff = $state.raw<ReadonlySet<RawSectionId>>(new Set())
  let rawHist = $state.raw<[Uint32Array, Uint32Array, Uint32Array] | null>(null)
  let rawCurveHist = $state.raw<[Uint32Array, Uint32Array, Uint32Array] | null>(null)
  let rawBefore = $state(false)
  let rawHistTimer = 0
  let rawNonce = 0
  let rawUndo: RawState[] = []
  let rawRedo: RawState[] = []
  let rawSettled: RawState = { values: {}, curves: linearCurves(), off: new Set() }
  const rawScratch = typeof document === 'undefined' ? null : document.createElement('canvas')
  const rawChanged = $derived(!rawIsIdentity(rawEffective(rawValues, rawOff), rawEffectiveCurves(rawCurves, rawOff)))

  const rawState = (): RawState => ({ values: rawValues, curves: rawCurves, off: rawOff })
  const rawParams = (): Record<string, number | string> => ({ ...rawValues, ...curveParams(rawCurves), [RAW_OFF_KEY]: rawOffMask(rawOff) })

  /** The sliders reach the layer; the compositor does the rest. */
  function showRaw(): void {
    const e = rawEdit
    if (!e) return
    e.layer.filterParams = { ...rawParams(), ...(rawBefore ? { [RAW_OFF_KEY]: RAW_ALL_OFF } : {}), nonce: rawNonce }
    e.layer.touch()
    requestRender()
  }

  function rawOutput(c: HTMLCanvasElement): void {
    const scratch = rawScratch
    if (!scratch) return
    rawHistogramCopy(c, scratch)
    if (rawHistTimer) return
    rawHistTimer = window.setTimeout(() => {
      rawHistTimer = 0
      if (!rawEdit) return
      rawHist = rawHistogramRead(scratch)
      rawCurveHist = rawEditing()?.curveInput(rawEffective(rawValues, rawOff)) ?? null
    }, 120)
  }

  function startCameraRaw(existing?: Layer): void {
    menu = null
    commitPending()
    if (!doc || busy || rawEdit) return
    if (!rawAvailable()) return toast(t('editor.raw.noGpu'))
    let layer = existing
    if (!layer) {
      layer = new Layer(t('editor.raw.title'), doc.width, doc.height)
      layer.kind = 'effect'
      layer.filterKind = 'cameraRaw'
      layer.filterParams = rawDefaults()
      // Only the selection is developed: it becomes the layer's mask.
      const clip = selectionClip()
      if (clip) {
        layer.mask = newCanvas(doc.width, doc.height)
        ctx2d(layer.mask).drawImage(clip, 0, 0)
      }
      placeDraft(layer)
    }
    const saved = { ...layer.filterParams }
    const values = rawDefaults()
    for (const k of Object.keys(values)) if (typeof saved[k] === 'number') values[k] = saved[k] as number
    rawValues = values
    rawOff = rawOffSet(typeof saved[RAW_OFF_KEY] === 'number' ? (saved[RAW_OFF_KEY] as number) : 0)
    rawCurves = curvesFrom(saved)
    rawSettled = rawState()
    rawUndo = []
    rawRedo = []
    rawPicking = false
    rawBefore = false
    rawHist = null
    rawCurveHist = null
    rawNonce = Date.now()
    setRawListener(rawOutput)
    rawEdit = { doc, layer, created: !existing, original: saved }
    showRaw()
  }

  function setRaw(key: string, value: number): void {
    rawValues = { ...rawValues, [key]: value }
    showRaw()
  }

  function setRawCurve(id: CurveId, points: CurvePoints): void {
    rawCurves = { ...rawCurves, [id]: points }
    showRaw()
  }

  function settleRaw(): void {
    const s = rawSettled
    if (s.values === rawValues && s.curves === rawCurves && s.off === rawOff) return
    if (JSON.stringify([s.values, s.curves, rawOffMask(s.off)]) === JSON.stringify([rawValues, rawCurves, rawOffMask(rawOff)])) return
    rawUndo.push(s)
    rawRedo = []
    rawSettled = rawState()
  }

  function setRawMany(values: RawValues): void {
    rawValues = { ...rawValues, ...values }
    settleRaw()
    showRaw()
  }

  function stepRaw(back: boolean): void {
    settleRaw()
    const from = back ? rawUndo : rawRedo
    const to = back ? rawRedo : rawUndo
    const state = from.pop()
    if (!state) return
    to.push(rawSettled)
    rawValues = state.values
    rawCurves = state.curves
    rawOff = state.off
    rawSettled = state
    showRaw()
  }

  function toggleRawSection(id: RawSectionId): void {
    const next = new Set(rawOff)
    if (!next.delete(id)) next.add(id)
    rawOff = next
    settleRaw()
    showRaw()
  }

  function setRawWhite(mode: 'asShot' | 'auto'): void {
    const engine = rawEditing()
    if (mode === 'asShot') setRawMany({ temperature: 0, tint: 0 })
    else if (engine) setRawMany(engine.autoWhite())
  }

  function pickRawWhite(p: { x: number; y: number }): void {
    const engine = rawEditing()
    rawPicking = false
    const c = engine?.colorAt(p.x, p.y)
    if (c) setRawMany(RawDeveloper.neutralize(c[0], c[1], c[2]))
  }

  function endRaw(): void {
    clearTimeout(rawHistTimer)
    rawHistTimer = 0
    setRawListener(null)
    rawRelease()
    rawEdit = null
    rawPicking = false
    rawBefore = false
    rawHist = null
    rawCurveHist = null
    requestRender()
  }

  function cancelRaw(): void {
    const e = rawEdit
    if (!e) return
    if (e.created) {
      ops.removeLayerById(e.doc, new History(), e.layer.id)
      e.doc.changed()
    } else {
      e.layer.filterParams = { ...e.original }
      e.layer.touch()
    }
    endRaw()
    stepDone()
  }

  function applyRaw(): void {
    const e = rawEdit
    if (!e) return
    if (e.created && !rawChanged) return cancelRaw()
    const after = rawParams()
    e.layer.filterParams = { ...after }
    e.layer.touch()
    if (e.created) commitDraft(e.layer, t('editor.raw.title'))
    else {
      const { layer, original: before, doc: d } = e
      history.label = t('editor.raw.title')
      history.execute({
        do: () => { layer.filterParams = { ...after }; layer.touch(); d.changed() },
        undo: () => { layer.filterParams = { ...before }; layer.touch(); d.changed() },
      })
    }
    endRaw()
    stepDone()
  }

  // Another picture opened meanwhile (a dropped file): the edit is dropped.
  $effect(() => {
    if (rawEdit && doc !== rawEdit.doc) cancelRaw()
  })

  // Leaving the Editor gives the GPU its memory back.
  $effect(() => () => {
    setRawListener(null)
    rawRelease()
  })

  /** The keys while the panel is open: the view and its own steps, nothing that edits the picture. */
  function rawKey(e: KeyboardEvent, k: string, ctrl: boolean): void {
    if (e.key === 'Escape') {
      if (document.querySelector('ul.menu[role="listbox"], .ctx-menu, .color-pop')) return e.preventDefault()
      e.preventDefault()
      e.stopPropagation()
      if (rawPicking) rawPicking = false
      else cancelRaw()
    } else if (e.target instanceof Element && e.target.closest('.color-pop')) {
      // The halftone's colours: the keys are the picker's own.
      return
    } else if (e.key === 'Enter' && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault()
      applyRaw()
    } else if (e.code === 'Space') {
      if (!e.repeat) space = true
      e.preventDefault()
    } else if (ctrl) {
      e.preventDefault()
      if (k === 'z') stepRaw(!e.shiftKey)
      else if (k === 'y') stepRaw(false)
      else if (k === '0') fit()
      else if (k === '1') actualSize()
      else if (k === '=' || k === '+') zoomAt(1.25)
      else if (k === '-') zoomAt(0.8)
    }
  }

  function clearPixels(): void {
    const l = paintable()
    if (!doc || !l) return
    const clip = selectionClip()
    ops.pixelEdit(doc, history, l, () => {
      if (clip) {
        l.ctx.save()
        l.ctx.globalCompositeOperation = 'destination-out'
        l.ctx.drawImage(clip, -l.x, -l.y)
        l.ctx.restore()
      } else {
        l.ctx.clearRect(0, 0, l.width, l.height)
      }
    })
    stepDone()
  }

  function fillSelection(color: Rgb): void {
    const l = paintable()
    if (!doc || !l) return
    const clip = selectionClip()
    ops.pixelEdit(doc, history, l, () => {
      l.cover(doc!.bounds())
      const c = newCanvas(doc!.width, doc!.height)
      const g = ctx2d(c)
      g.fillStyle = css(color)
      g.fillRect(0, 0, c.width, c.height)
      if (clip) {
        g.globalCompositeOperation = 'destination-in'
        g.drawImage(clip, 0, 0)
      }
      l.ctx.drawImage(c, -l.x, -l.y)
    })
    stepDone()
  }

  function deletePicked(): void {
    history.label = t('editor.menu.deleteLayer')
    if (!doc) return
    commitPending()
    const ids = doc.pickedLayers().map((l) => l.id)
    if (ids.length === 0) return
    ops.deleteLayersById(doc, history, ids, t('editor.layer'))
    stepDone()
  }

  function newLayer(): void {
    if (!doc) return
    ops.addLayer(doc, history, new Layer(ops.uniqueName(doc, t('editor.layer')), doc.width, doc.height))
    stepDone()
  }

  function select(mask: Mask | null): void {
    if (!mask && history.label !== t('editor.menu.deselect')) return labeled(t('editor.menu.deselect'), () => select(null))
    if (!doc) return
    ops.setSelection(doc, history, mask && !isEmpty(mask) ? mask : null)
    stepDone()
  }

  function applySelectionShape(shape: Mask, mode: CombineMode): void {
    if (!doc) return
    select(combine(mode === 'replace' ? null : doc.selection, shape, mode))
  }

  /** Grow / Shrink as the dialog's slider stands, shown before Apply. */
  let selPreview = $state.raw<Mask | null>(null)
  let selPreviewFrame = 0

  // Grow and Shrink are sliders and the outline follows them live (author, 2.7.13).
  $effect(() => {
    const kind = dialog
    const amount = dlgAmount
    cancelAnimationFrame(selPreviewFrame)
    if (kind !== 'grow' && kind !== 'shrink') {
      if (untrack(() => selPreview)) {
        selPreview = null
        requestRender()
      }
      return
    }
    selPreviewFrame = requestAnimationFrame(() => {
      const m = doc?.selection
      if (!m || dialog !== kind) return
      const px = Math.round(amount)
      selPreview = px > 0 ? (kind === 'grow' ? growMask(m, px) : shrinkMask(m, px)) : null
      requestRender()
    })
  })

  function modifySelection(kind: 'feather' | 'grow' | 'shrink', amount: number): void {
    history.label = stepName(t(`editor.menu.${kind}`))
    dialog = null
    const m = doc?.selection
    if (!m || amount <= 0) return
    select(kind === 'feather' ? featherMask(m, amount) : kind === 'grow' ? growMask(m, Math.round(amount)) : shrinkMask(m, Math.round(amount)))
  }

  function wholeRect(): Rect | null {
    return doc ? { x: 0, y: 0, width: doc.width, height: doc.height } : null
  }

  function isWhole(r: Rect | null): boolean {
    return !!doc && !!r && r.x === 0 && r.y === 0 && r.width === doc.width && r.height === doc.height
  }

  // The Crop tool starts on a frame round the whole picture, and comes back to
  // one after a crop or an undo changes the size (author, 2.7.13).
  $effect(() => {
    if (tool !== 'crop' || !doc) return
    void [doc.width, doc.height]
    untrack(() => {
      cropRect = wholeRect()
      cropStretch = false
      requestRender()
    })
  })

  /** Which frame edges are under the pointer (8 screen px either side). */
  function cropHit(p: { x: number; y: number }): CropEdges | null {
    const r = cropRect
    if (!r) return null
    const tol = 8 / view.zoom
    if (p.x < r.x - tol || p.x > r.x + r.width + tol || p.y < r.y - tol || p.y > r.y + r.height + tol) return null
    const e: CropEdges = { l: Math.abs(p.x - r.x) < tol, r: Math.abs(p.x - r.x - r.width) < tol, t: Math.abs(p.y - r.y) < tol, b: Math.abs(p.y - r.y - r.height) < tol }
    if (e.l && e.r) e.r = false
    if (e.t && e.b) e.b = false
    return e.l || e.r || e.t || e.b ? e : null
  }

  function cropCursorFor(e: CropEdges | null): string | null {
    if (!e) return null
    if ((e.l && e.t) || (e.r && e.b)) return 'nwse-resize'
    if ((e.r && e.t) || (e.l && e.b)) return 'nesw-resize'
    return e.l || e.r ? 'ew-resize' : 'ns-resize'
  }

  /** Crops to the frame, or with Ctrl held on the last drag stretches the picture to its size. */
  function applyCrop(): void {
    history.label = t('editor.tool.crop')
    const r = cropRect
    const stretch = cropStretch
    cropStretch = false
    cropRect = null
    if (doc && r && !(stretch ? r.width === doc.width && r.height === doc.height : isWhole(r))) {
      if (stretch) ops.resizeImage(doc, history, r.width, r.height, true)
      else ops.resizeCanvas(doc, history, r.width, r.height, -r.x, -r.y)
      stepDone()
      fit()
    }
    // Applied, the Crop tool is done: back to the tool used before it (author, 2.7.14).
    setTool(toolBeforeCrop)
  }

  function resetCrop(): void {
    cropRect = wholeRect()
    cropStretch = false
    requestRender()
  }

  // Image > Semi-transparent pixels (author, 2.7.13, 2.9.2): every pixel that
  // is neither empty nor solid becomes one or the other, by the Threshold
  // slider, as Repix's threshold does: at least that opaque becomes solid,
  // less becomes empty. No value leaves a semi-transparent pixel; the slider
  // only moves how many are filled in and how many are removed. Inside the
  // selection if there is one.
  let semiThreshold = $state(50)
  let semiLayer: Layer | null = null
  let semiSrc: ImageData | null = null
  let semiFrame = 0

  function startSemiTransparent(): void {
    menu = null
    const l = paintable()
    if (!doc || !l) return
    semiLayer = l
    semiSrc = l.ctx.getImageData(0, 0, l.width, l.height)
    dialog = 'semiAlpha'
  }

  function semiCanvas(): HTMLCanvasElement | null {
    const l = semiLayer
    const src = semiSrc
    if (!doc || !l || !src) return null
    const sel = doc.selection
    // 100 % keeps nothing: a semi-transparent pixel is below 255.
    const cut = (semiThreshold / 100) * 255
    const lut = new Uint8ClampedArray(256)
    for (let a = 1; a < 255; a++) lut[a] = a >= cut ? 255 : 0
    const img = new ImageData(new Uint8ClampedArray(src.data), src.width, src.height)
    const d = img.data
    for (let y = 0, p = 0; y < src.height; y++) {
      const dy = y + l.y
      for (let x = 0; x < src.width; x++, p += 4) {
        const a = d[p + 3]!
        if (a === 0 || a === 255) continue
        let k = 1
        if (sel) {
          const dx = x + l.x
          k = dx < 0 || dy < 0 || dx >= sel.width || dy >= sel.height ? 0 : sel.data[dy * sel.width + dx]! / 255
          if (k <= 0) continue
        }
        const na = Math.round(a + (lut[a]! - a) * k)
        if (na === 0) d[p] = d[p + 1] = d[p + 2] = 0
        d[p + 3] = na
      }
    }
    const c = newCanvas(img.width, img.height)
    ctx2d(c).putImageData(img, 0, 0)
    return c
  }

  // Live: the layer shows the result while the slider moves.
  $effect(() => {
    if (dialog !== 'semiAlpha') return
    void semiThreshold
    cancelAnimationFrame(semiFrame)
    semiFrame = requestAnimationFrame(() => {
      const l = semiLayer
      const c = dialog === 'semiAlpha' ? semiCanvas() : null
      if (!l || !c) return
      filterPreview = { layer: l, canvas: c, x: l.x, y: l.y, key: 'semiAlpha', exact: true }
      requestRender()
    })
  })

  function closeSemiTransparent(): void {
    cancelAnimationFrame(semiFrame)
    semiLayer = null
    semiSrc = null
    filterPreview = null
    if (dialog === 'semiAlpha') dialog = null
    requestRender()
  }

  function applySemiTransparent(): void {
    const l = semiLayer
    cancelAnimationFrame(semiFrame)
    if (!doc || !l) return closeSemiTransparent()
    const result = filterPreview?.layer === l && filterPreview.key === 'semiAlpha' ? filterPreview.canvas : semiCanvas()
    if (!result) return closeSemiTransparent()
    history.label = t('editor.menu.removeSemiTransparent')
    ops.pixelEdit(doc, history, l, () => {
      l.ctx.save()
      l.ctx.globalCompositeOperation = 'copy'
      l.ctx.drawImage(result, 0, 0)
      l.ctx.restore()
    })
    closeSemiTransparent()
    stepDone()
  }

  function cropToSelection(): void {
    if (!doc) return
    const r = doc.selection ? maskBounds(doc.selection) : null
    if (!r) return
    ops.resizeCanvas(doc, history, r.width, r.height, -r.x, -r.y)
    stepDone()
    fit()
  }

  /** The layers the Image menu, filters and adjustments work on: the picked ones. */
  function targetLayers(): Layer[] {
    return doc?.pickedLayers() ?? []
  }

  /** Replaces every target layer by `make(layer)` as one undo step. */
  function layerEdit(make: (l: Layer) => Layer | null): void {
    if (!doc) return
    const all = targetLayers()
    const targets = all.filter((l) => !l.locked)
    if (targets.length === 0) {
      if (all.length > 0) toast(t('editor.layerLocked'))
      return
    }
    const pairs = targets.map((l) => [l, make(l)] as const).filter((p): p is readonly [Layer, Layer] => p[1] !== null)
    if (pairs.length === 0) {
      toast(t('editor.nothingToTransform'))
      return
    }
    const d = doc
    const keep = new Set(all.map((l) => l.id))
    ops.docEdit(d, history, () => {
      // swapLayer moves the active mark to the new layer as well.
      for (const [l, n] of pairs) ops.swapLayer(d, l, n)
      d.picked = [...pairs.map(([, n]) => n.id), ...d.picked.filter((id) => keep.has(id))]
    })
    stepDone()
  }

  /** Image size: the content of the target layers, scaled from its top-left corner. */
  let dlgBase: Rect | null = null

  function imageSize(): void {
    history.label = stepName(t('editor.menu.imageSize'))
    dialog = null
    const base = dlgBase
    if (!doc || !base) return
    const sx = Math.max(1, Math.round(dlgWidth)) / base.width
    const sy = Math.max(1, Math.round(dlgHeight)) / base.height
    if (sx === 1 && sy === 1) return
    layerEdit((l) => scaleLayer(l, sx, sy, { x: base.x, y: base.y }, dlgSmooth))
  }

  function canvasSize(): void {
    history.label = stepName(t('editor.menu.canvasSize'))
    dialog = null
    if (!doc) return
    const w = Math.max(1, Math.round(dlgWidth))
    const h = Math.max(1, Math.round(dlgHeight))
    ops.resizeCanvas(doc, history, w, h, Math.round((w - doc.width) / 2), Math.round((h - doc.height) / 2))
    stepDone()
    fit()
  }

  function openSizeDialog(kind: 'imageSize' | 'canvasSize'): void {
    if (!doc) return
    menu = null
    if (kind === 'imageSize') {
      const base = unionRects(targetLayers().map(contentBounds).filter((r): r is Rect => r !== null))
      if (!base) {
        toast(t('editor.nothingToTransform'))
        return
      }
      dlgBase = base
      dlgWidth = base.width
      dlgHeight = base.height
    } else {
      dlgWidth = doc.width
      dlgHeight = doc.height
    }
    dialog = kind
    menu = null
  }

  function setDlgWidth(v: number): void {
    if (dialog === 'imageSize' && dlgKeep && dlgBase) dlgHeight = Math.max(1, Math.round((v * dlgBase.height) / dlgBase.width))
    if (dialog === 'new' && newKeep && v > 0) dlgHeight = Math.max(1, Math.min(30000, Math.round(v / newRatio)))
    dlgWidth = v
  }

  function setDlgHeight(v: number): void {
    if (dialog === 'imageSize' && dlgKeep && dlgBase) dlgWidth = Math.max(1, Math.round((v * dlgBase.width) / dlgBase.height))
    if (dialog === 'new' && newKeep && v > 0) dlgWidth = Math.max(1, Math.min(30000, Math.round(v * newRatio)))
    dlgHeight = v
  }

  function undo(): void {
    if (gesture) return
    if (xform) return undoTransformStep()
    if (!history.undo()) return
    stepDone()
  }

  function redo(): void {
    if (gesture) return
    if (xform) return redoTransformStep()
    if (!history.redo()) return
    stepDone()
  }

  // ---- History panel ---------------------------------------------------------------
  // Photoshop's History (author, 2026-11-05): its own column between the canvas and
  // the side panel, open by default; » folds it to a strip at the right, a click on
  // the strip opens it again. The first row is the document as opened; a click on a
  // row goes back (or forward) to the state after that step. Undone steps stay greyed
  // until a new step replaces them.

  const HISTORY_OPEN_KEY = 'morytools.editor.historyOpen'
  let historyOpen = $state(localStorage.getItem(HISTORY_OPEN_KEY) !== '0')

  function toggleHistory(): void {
    historyOpen = !historyOpen
    localStorage.setItem(HISTORY_OPEN_KEY, historyOpen ? '1' : '0')
  }

  const historyRows = $derived.by(() => {
    void steps
    void history
    return history.steps.map((s) => {
      const label = s.label ?? t('editor.history.edit')
      const icon = TOOLS.find((tl) => t(`editor.tool.${tl.id}`) === label)?.icon ?? HISTORY_STEP_ICON
      return { label, icon }
    })
  })
  const historyAt = $derived((void steps, history.position))

  function goToStep(position: number): void {
    if (gesture) return
    commitPending()
    if (xform) return
    history.goTo(Math.min(position, history.steps.length))
    stepDone()
  }

  // ---- filters (Rust) ------------------------------------------------------------

  /** The active layer staged for Rust once per filter dialog: the knobs re-run only the filter. */
  interface FilterInput {
    layer: Layer
    version: number
    input: string
    selection: string | null
    x: number
    y: number
  }
  let filterInput: FilterInput | null = null
  /**
   * The filtered layer shown in place of the real one while the dialog is open.
   * `exact` is false for a quick look made from a smaller copy (see preview()):
   * OK never applies that one.
   */
  let filterPreview = $state.raw<{ layer: Layer; canvas: HTMLCanvasElement; x: number; y: number; key: string; exact: boolean } | null>(null)
  /** A preview run is in flight; `previewAgain` asks for one more with the newest knob values. */
  let previewBusy = false
  let previewAgain = false
  /** The full-size run that follows a quick look once the knobs rest. */
  let fullTimer = 0
  let fullRunning = false

  function openFilter(def: FilterDef): void {
    menu = null
    if (!doc?.layer || busy) return
    if (doc.layer.kind === 'smart' || doc.layer.kind === 'text') {
      toast(t(doc.layer.kind === 'text' ? 'editor.text.paint' : 'editor.smart.paint'))
      return
    }
    filterDef = def
    filterValues = startValues(def)
    if (def.kind === 'addNoise') filterValues.seed = Math.floor(Math.random() * 0xffffffff)
    filterSettled = filterValues
    filterUndo = []
    filterRedo = []
    filterInput = null
    filterPreview = null
    if (def.params.length === 0) void runFilter()
    else {
      dialog = 'filter'
      requestPreview()
    }
  }

  function openLayerFilter(layer: Layer, def: FilterDef, created = false): void {
    if (!doc || busy) return
    editingLayer = layer
    createdLayer = created
    filterDef = def
    originalLayerParams = { ...layer.filterParams }
    filterValues = Object.fromEntries(def.params.map((p) => [p.key, (layer.filterParams[p.key] as number | boolean | undefined) ?? p.value]))
    if (def.kind === 'addNoise') filterValues.seed = typeof layer.filterParams.seed === 'number' ? layer.filterParams.seed : Math.floor(Math.random() * 0xffffffff)
    filterSettled = { ...filterValues }
    filterUndo = []
    filterRedo = []
    filterInput = null
    filterPreview = null
    if (def.params.length === 0) {
      layer.filterKind = def.kind
      layer.filterParams = {}
      layer.touch()
      if (created) commitDraft(layer, t(`editor.filter.${def.kind}`))
      requestRender()
      editingLayer = null
      createdLayer = false
      stepDone()
      return
    }
    layer.filterKind = def.kind
    layer.filterParams = { ...filterValues }
    dialog = 'filter'
    requestRender()
  }

  /**
   * A layer made from the button row waits outside History while its dialog is
   * open: OK records one step that adds it with its final settings, Cancel leaves
   * nothing behind (author: one action, one History row).
   */
  function placeDraft(layer: Layer): void {
    if (!doc) return
    ops.addLayer(doc, new History(), layer)
    doc.changed()
    stepDone()
  }

  function dropDraft(layer: Layer): void {
    if (!doc) return
    ops.removeLayerById(doc, new History(), layer.id)
    doc.changed()
  }

  function commitDraft(layer: Layer, label: string): void {
    if (!doc) return
    dropDraft(layer)
    history.label = label
    ops.addLayer(doc, history, layer)
  }

  function createFilterLayer(kind: 'modifier' | 'effect', def: FilterDef): void {
    if (!doc) return
    const layer = new Layer(t(`editor.filter.${def.kind}`), doc.width, doc.height)
    layer.kind = kind
    layer.filterKind = def.kind
    layer.filterParams = startValues(def)
    placeDraft(layer)
    openLayerFilter(layer, def, true)
  }

  function editLayer(layer: Layer): void {
    if (layer.kind === 'smart') return enterContents(layer)
    if (layer.kind === 'text') {
      commitPending()
      const l = doc?.find(layer.id)
      if (!l?.text) return
      setTool('text')
      return beginText({ x: l.x, y: l.y }, l)
    }
    if (layer.kind === 'fill') return openFill(layer)
    if ((layer.kind === 'gradient' || layer.kind === 'gradientMap') && layer.gradientValue) return openGradient(layer)
    if (layer.filterKind === 'cameraRaw') return startCameraRaw(layer)
    if ((layer.kind === 'modifier' || layer.kind === 'effect') && layer.filterKind) {
      const def = FILTERS.find((f) => f.kind === layer.filterKind)
      if (def) openLayerFilter(layer, def)
    }
  }

  function openFill(layer?: Layer): void {
    if (!doc) return
    fillLayer = layer ?? null
    createdFill = !layer
    originalFillColor = layer?.fillColor ?? '#808080'
    const hexValue = layer?.fillColor ?? '#808080'
    fillColorValue = [parseInt(hexValue.slice(1, 3), 16), parseInt(hexValue.slice(3, 5), 16), parseInt(hexValue.slice(5, 7), 16)] as Rgb
    if (!layer) {
      const created = Layer.fill(t('editor.newFill'), doc.width, doc.height, hexValue)
      placeDraft(created)
      fillLayer = created
    }
    dialog = 'fill'
  }

  function fillHex(): string { return '#' + fillColorValue.map((n) => n.toString(16).padStart(2, '0')).join('') }

  function finishFill(cancel = false): void {
    const layer = fillLayer
    if (!layer || !doc) { dialog = null; return }
    if (cancel) {
      if (createdFill) dropDraft(layer)
      else { layer.fillColor = originalFillColor; layer.ctx.clearRect(0, 0, layer.width, layer.height); layer.ctx.fillStyle = originalFillColor; layer.ctx.fillRect(0, 0, layer.width, layer.height); layer.touch() }
    } else if (createdFill) {
      layer.fillColor = fillHex()
      layer.touch()
      commitDraft(layer, t('editor.newFill'))
    } else {
      history.label = t('editor.newFill')
      const before = originalFillColor
      const after = fillHex()
      const d = doc
      history.execute({
        do: () => { layer.fillColor = after; layer.touch(); d.changed() },
        undo: () => { layer.fillColor = before; layer.ctx.clearRect(0, 0, layer.width, layer.height); layer.ctx.fillStyle = before; layer.ctx.fillRect(0, 0, layer.width, layer.height); layer.touch(); d.changed() },
      })
    }
    fillLayer = null
    dialog = null
    stepDone()
  }

  function defaultGradient(): GradientValue {
    const p = GRADIENT_PRESETS.find((x) => x.id === 'ink') ?? GRADIENT_PRESETS[0]!
    return { gradient: $state.snapshot(p.gradient), style: 'linear', params: { angle: 0, scale: 100, reverse: false, center: { x: doc!.width / 2, y: doc!.height / 2 } } }
  }

  function openGradient(layer?: Layer): void {
    if (!doc) return
    gradientLayer = layer ?? null
    createdGradient = !layer
    originalGradientValue = layer?.gradientValue ? $state.snapshot(layer.gradientValue) : null
    gradientValue = layer?.gradientValue ? $state.snapshot(layer.gradientValue) : defaultGradient()
    if (!layer) {
      const created = gradientValue && Layer.gradient(t('editor.gradientTip'), doc.width, doc.height, gradientValue)
      if (!created) return
      created.kind = 'gradient'
      placeDraft(created)
      gradientLayer = created
    }
    dialog = 'gradient'
  }

  function createGradient(kind: 'gradient' | 'gradientMap'): void {
    if (!doc) return
    const value = defaultGradient()
    const layer = kind === 'gradientMap' ? Layer.gradientMap(t('editor.gradientMapTip'), doc.width, doc.height, value) : Layer.gradient(t('editor.gradientTip'), doc.width, doc.height, value)
    gradientLayer = layer
    gradientValue = value
    createdGradient = true
    placeDraft(layer)
    dialog = 'gradient'
  }

  function finishGradient(cancel = false): void {
    const layer = gradientLayer
    const value = gradientValue
    if (!layer || !doc || !value) { dialog = null; return }
    if (cancel) {
      if (createdGradient) dropDraft(layer)
      else if (originalGradientValue) { layer.gradientValue = $state.snapshot(originalGradientValue); layer.touch() }
    } else if (createdGradient) {
      layer.gradientValue = $state.snapshot(value) as GradientValue
      layer.touch()
      commitDraft(layer, t(layer.kind === 'gradientMap' ? 'editor.gradientMapTip' : 'editor.gradientTip'))
    } else {
      const before = originalGradientValue ? $state.snapshot(originalGradientValue) : null
      const after = $state.snapshot(value)
      const d = doc
      history.label = t(layer.kind === 'gradientMap' ? 'editor.gradientMapTip' : 'editor.gradientTip')
      history.execute({ do: () => { layer.gradientValue = $state.snapshot(after); layer.touch(); d.changed() }, undo: () => { if (before) layer.gradientValue = $state.snapshot(before); layer.touch(); d.changed() } })
    }
    gradientLayer = null
    gradientValue = null
    dialog = null
    stepDone()
  }

  function setFilterValue(key: string, v: number | boolean): void {
    filterValues = { ...filterValues, [key]: v }
    showFilterValues()
  }

  /** The knob values reach the picture: an adjustment layer at once, a filter through its preview. */
  function showFilterValues(): void {
    if (editingLayer) { editingLayer.filterParams = { ...filterValues }; editingLayer.touch(); requestRender() }
    requestPreview()
  }

  // Ctrl+Z / Ctrl+Y inside a filter dialog step through its knob values, one step per
  // released slider or typed number. They live only as long as the dialog and never
  // reach the History panel (author, 2026-11-05).
  let filterUndo: Record<string, number | boolean>[] = []
  let filterRedo: Record<string, number | boolean>[] = []
  /** The values as of the last finished change: what one Ctrl+Z goes back to. */
  let filterSettled: Record<string, number | boolean> = {}

  function settleFilter(): void {
    if (JSON.stringify(filterValues) === JSON.stringify(filterSettled)) return
    filterUndo.push(filterSettled)
    filterRedo = []
    filterSettled = filterValues
  }

  function stepFilter(back: boolean): void {
    settleFilter()
    const from = back ? filterUndo : filterRedo
    const to = back ? filterRedo : filterUndo
    const values = from.pop()
    if (!values) return
    to.push(filterValues)
    filterValues = values
    filterSettled = values
    showFilterValues()
  }

  function filterKey(): string {
    return JSON.stringify([filterDef?.kind, filterValues])
  }

  /**
   * Live preview while a knob is dragged: a run starts at once; changes that
   * come in while it works are folded into one more run with the latest values,
   * so the picture follows the slider without queueing every step.
   */
  let previewFrame = 0
  function requestPreview(): void {
    window.clearTimeout(fullTimer)
    if (filterDef && gpuKind(filterDef.kind) && !editingLayer) {
      // On the GPU a preview takes a few milliseconds: one per frame, however fast the slider moves.
      if (!previewFrame) previewFrame = requestAnimationFrame(() => ((previewFrame = 0), void preview()))
      return
    }
    if (previewBusy) {
      previewAgain = true
      // A full-size run for old values would hold the slider back: drop it.
      if (fullRunning) cancelJob()
    } else void preview()
  }

  function closeFilter(): void {
    previewAgain = false
    window.clearTimeout(fullTimer)
    filterSource = null
    if (jobId) void ipc.cancelJob(jobId)
    jobId = null
    if (editingLayer && doc) {
      if (createdLayer) dropDraft(editingLayer)
      else { editingLayer.filterParams = { ...originalLayerParams }; editingLayer.touch() }
      editingLayer = null
      stepDone()
    }
    filterPreview = null
    filterInput = null
    if (dialog === 'filter') dialog = null
    requestRender()
  }

  /** The layer (grown to cover the document, so the selection lines up) and the selection as PNGs in staging. */
  async function stageFilterInput(l: Layer): Promise<FilterInput> {
    if (filterInput && filterInput.layer === l && filterInput.version === l.version) return filterInput
    const d = doc!
    const x = Math.min(l.x, 0)
    const y = Math.min(l.y, 0)
    const w = Math.max(l.x + l.width, d.width) - x
    const h = Math.max(l.y + l.height, d.height) - y
    const c = newCanvas(w, h)
    ctx2d(c).drawImage(l.canvas, l.x - x, l.y - y)
    const input = await stageCanvas(c, `layer-${l.id}`)
    let selection: string | null = null
    const clip = selectionClip()
    if (clip) {
      const m = newCanvas(w, h)
      const g = ctx2d(m)
      g.fillStyle = '#000'
      g.fillRect(0, 0, w, h)
      g.drawImage(clip, -x, -y)
      selection = await stageCanvas(m, `mask-${l.id}`)
    }
    filterInput = { layer: l, version: l.version, input, selection, x, y }
    return filterInput
  }

  /** Runs the filter in Rust; null when a newer run replaced this one. */
  async function computeFilter(def: FilterDef, l: Layer, values = filterValues): Promise<{ canvas: HTMLCanvasElement; x: number; y: number; key: string } | null> {
    const key = filterKey()
    const staged = await stageFilterInput(l)
    if (jobId) void ipc.cancelJob(jobId)
    const id = ipc.newJobId('editor')
    jobId = id
    try {
      const out = await ipc.editorFilter(id, staged.input, staged.selection, buildFilter(def, values, { primary, secondary }))
      if (jobId !== id) return null
      const img = await loadPicture(ipc.fileUrl(out))
      const size = pictureSize(img)
      const c = newCanvas(size.w, size.h)
      ctx2d(c).drawImage(img, 0, 0)
      dropPicture(img)
      return { canvas: c, x: staged.x, y: staged.y, key }
    } finally {
      if (jobId === id) jobId = null
    }
  }

  // Live preview, as Photoshop does it (author, 2026-11-06: knobs lagged for
  // seconds). Colour adjustments run on the GPU (core/adjust.ts) and are
  // exact at once. Other filters show a quick look first, made in Rust from a
  // copy of about a megapixel with sizes scaled to match, so the picture
  // follows the slider; when the knobs rest the full-size result replaces it.
  // Neither path writes or reads a PNG: pixels go to Rust raw (D-062).

  /** The layer grown to cover the document (so the selection lines up), as the filters see it. */
  let filterSource: { layer: Layer; version: number; canvas: HTMLCanvasElement; x: number; y: number } | null = null

  function sourceFor(l: Layer): { canvas: HTMLCanvasElement; x: number; y: number } {
    if (filterSource && filterSource.layer === l && filterSource.version === l.version) return filterSource
    const d = doc!
    const x = Math.min(l.x, 0)
    const y = Math.min(l.y, 0)
    const c = newCanvas(Math.max(l.x + l.width, d.width) - x, Math.max(l.y + l.height, d.height) - y)
    ctx2d(c).drawImage(l.canvas, l.x - x, l.y - y)
    filterSource = { layer: l, version: l.version, canvas: c, x, y }
    return filterSource
  }

  /** `filtered` where the selection is, `src` elsewhere (both cover the same area at x, y). */
  function withinSelection(src: HTMLCanvasElement, filtered: HTMLCanvasElement, x: number, y: number): HTMLCanvasElement {
    const clip = selectionClip()
    if (!clip) return filtered
    const out = newCanvas(src.width, src.height)
    const g = ctx2d(out)
    g.drawImage(src, 0, 0)
    g.globalCompositeOperation = 'destination-out'
    g.drawImage(clip, -x, -y)
    const f = ctx2d(filtered)
    f.globalCompositeOperation = 'destination-in'
    f.drawImage(clip, -x, -y)
    f.globalCompositeOperation = 'source-over'
    g.globalCompositeOperation = 'lighter'
    g.drawImage(filtered, 0, 0)
    g.globalCompositeOperation = 'source-over'
    return out
  }

  /**
   * The filter done on the GPU (core/gpufilters.ts): exact, full size and
   * synchronous, nothing read back or sent to Rust. Null without WebGL2.
   * The output canvas is reused from one slider step to the next, so a drag
   * does not make a document-sized canvas per frame.
   */
  let gpuOut: HTMLCanvasElement | null = null
  function gpuFilter(def: FilterDef, values: Record<string, number | boolean>, l: Layer): { canvas: HTMLCanvasElement; x: number; y: number } | null {
    if (!gpuKind(def.kind)) return null
    const src = sourceFor(l)
    if (!gpuOut || gpuOut.width !== src.canvas.width || gpuOut.height !== src.canvas.height) gpuOut = newCanvas(src.canvas.width, src.canvas.height)
    if (!filterInto(gpuOut, src.canvas, buildFilter(def, values, { primary, secondary }))) return null
    const out = selectionClip() ? withinSelection(src.canvas, gpuOut, src.x, src.y) : gpuOut
    return { canvas: out, x: src.x, y: src.y }
  }

  /** Pixels of the quick look: about this many. */
  const QUICK_PIXELS = 1_000_000

  /**
   * The filter for a copy scaled by `k`: sizes in pixels shrink with it.
   * Null when the filter's look depends on the pixel grid itself (pixelate,
   * noise): those are cheap and always run full size.
   */
  function scaledFilter(f: EditorFilter, k: number): EditorFilter | null {
    const v = f as unknown as Record<string, number>
    switch (f.kind) {
      case 'gaussianBlur': return { ...f, radius: Math.max(0.1, v.radius! * k) } as EditorFilter
      case 'motionBlur': return { ...f, distance: Math.max(1, v.distance! * k) } as EditorFilter
      case 'sharpen': return { ...f, radius: Math.max(0.1, v.radius! * k) } as EditorFilter
      case 'crystallize':
      case 'pointillize':
        return { ...f, cell: Math.max(2, Math.round(v.cell! * k)) } as EditorFilter
      case 'fragment': return { ...f, distance: Math.max(1, v.distance! * k) } as EditorFilter
      case 'wind': return { ...f, strength: Math.max(1, v.strength! * k) } as EditorFilter
      case 'emboss': return { ...f, height: Math.max(1, v.height! * k) } as EditorFilter
      case 'tiles':
      case 'twirl':
      case 'spherize':
        return f
      default:
        return null
    }
  }

  /** Runs a filter in Rust on raw pixels; `quick` uses a smaller copy. Null when a newer run replaced it. */
  async function rawFilter(def: FilterDef, values: Record<string, number | boolean>, l: Layer, quick: boolean): Promise<{ canvas: HTMLCanvasElement; x: number; y: number; exact: boolean } | null> {
    const src = sourceFor(l)
    const full = buildFilter(def, values, { primary, secondary })
    const W = src.canvas.width
    const H = src.canvas.height
    const k = quick ? Math.min(1, Math.sqrt(QUICK_PIXELS / (W * H))) : 1
    const scaled = k < 1 ? scaledFilter(full, k) : null
    const filter = scaled ?? full
    const kk = scaled ? k : 1
    const w = Math.max(1, Math.round(W * kk))
    const h = Math.max(1, Math.round(H * kk))
    const work = newCanvas(w, h)
    const g = work.getContext('2d', { willReadFrequently: true })!
    g.imageSmoothingQuality = 'high'
    g.drawImage(src.canvas, 0, 0, w, h)
    const image = g.getImageData(0, 0, w, h)
    if (jobId) void ipc.cancelJob(jobId)
    const id = ipc.newJobId('editor')
    jobId = id
    try {
      const px = await ipc.editorFilterRaw(id, image, filter)
      if (jobId !== id) return null
      g.putImageData(new ImageData(px, w, h), 0, 0)
    } finally {
      if (jobId === id) jobId = null
    }
    let out = work
    if (kk < 1) {
      out = newCanvas(W, H)
      const o = ctx2d(out)
      o.imageSmoothingQuality = 'high'
      o.drawImage(work, 0, 0, W, H)
    }
    return { canvas: withinSelection(src.canvas, out, src.x, src.y), x: src.x, y: src.y, exact: kk === 1 }
  }

  async function preview(): Promise<void> {
    const def = filterDef
    if (editingLayer) return
    const l = doc?.layer
    if (!def || !l || dialog !== 'filter') return
    const gpu = gpuFilter(def, filterValues, l)
    if (gpu) {
      filterPreview = { layer: l, ...gpu, key: filterKey(), exact: true }
      requestRender()
      return
    }
    previewBusy = true
    let settled = false
    try {
      do {
        previewAgain = false
        const key = filterKey()
        const r = await rawFilter(def, filterValues, l, true)
        if (r && dialog === 'filter' && filterDef === def && key === filterKey()) {
          filterPreview = { layer: l, ...r, key }
          requestRender()
        }
      } while (previewAgain && dialog === 'filter' && filterDef === def)
      settled = true
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') toast(errorText(err))
    } finally {
      previewBusy = false
      // Another filter opened (or a knob moved) while this run was being cancelled.
      if (previewAgain && dialog === 'filter') void preview()
      else if (settled && filterPreview && !filterPreview.exact) fullTimer = window.setTimeout(() => void fullPreview(), 250)
    }
  }

  /** The knobs rest: the full-size result replaces the quick look. */
  async function fullPreview(): Promise<void> {
    const def = filterDef
    const l = doc?.layer
    if (!def || !l || dialog !== 'filter' || previewBusy || editingLayer) return
    previewBusy = true
    fullRunning = true
    try {
      const key = filterKey()
      const r = await rawFilter(def, filterValues, l, false)
      if (r && dialog === 'filter' && filterDef === def && key === filterKey()) {
        filterPreview = { layer: l, ...r, key }
        requestRender()
      }
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') toast(errorText(err))
    } finally {
      previewBusy = false
      fullRunning = false
      if (previewAgain && dialog === 'filter') void preview()
    }
  }

  async function runFilter(): Promise<void> {
    const def = filterDef
    if (def) rememberValues(def, filterValues)
    if (editingLayer && doc && createdLayer) {
      editingLayer.filterParams = { ...filterValues }
      commitDraft(editingLayer, t(`editor.filter.${def?.kind ?? 'brightnessContrast'}`))
      editingLayer = null
      createdLayer = false
      dialog = null
      stepDone()
      return
    }
    if (editingLayer && doc) {
      history.label = t(`editor.filter.${def?.kind ?? 'brightnessContrast'}`)
      const layer = editingLayer
      const before = { ...originalLayerParams }
      const after = { ...filterValues }
      const d = doc
      history.execute({
        do: () => { layer.filterParams = { ...after }; layer.touch(); d.changed() },
        undo: () => { layer.filterParams = { ...before }; layer.touch(); d.changed() },
      })
      editingLayer = null
      createdLayer = false
      dialog = null
      stepDone()
      return
    }
    const l = paintable()
    previewAgain = false
    if (!doc || !l || !def || busy) return closeFilter()
    let result: { canvas: HTMLCanvasElement; x: number; y: number; key?: string } | null =
      filterPreview && filterPreview.exact && filterPreview.layer === l && filterPreview.key === filterKey() ? filterPreview : gpuFilter(def, filterValues, l)
    const values = filterValues
    dialog = null
    if (!result) {
      busy = t(`editor.filter.${def.kind}`)
      try {
        result = await computeFilter(def, l)
      } catch (e) {
        const err = ipc.asMoryError(e)
        if (err.code !== 'cancelled') toast(errorText(err))
      } finally {
        busy = null
      }
    }
    closeFilter()
    if (!result || !doc) return
    const d = doc
    // The other picked layers get the same filter (the preview showed the active one).
    const results = new Map<Layer, { canvas: HTMLCanvasElement; x: number; y: number }>([[l, result]])
    const others = d.pickedLayers().filter((x) => x !== l && !x.locked && x.visible && x.kind !== 'smart' && x.kind !== 'text')
    if (others.length > 0) {
      busy = t(`editor.filter.${def.kind}`)
      try {
        for (const o of others) {
          const r = gpuFilter(def, values, o) ?? (await computeFilter(def, o, values))
          if (!r) return
          results.set(o, r)
        }
      } catch (e) {
        const err = ipc.asMoryError(e)
        if (err.code !== 'cancelled') toast(errorText(err))
        return
      } finally {
        busy = null
        filterInput = null
      }
    }
    history.label = t(`editor.filter.${def.kind}`)
    ops.docEdit(d, history, () => {
      for (const [layer, r] of results) {
        const n = layer.clone(layer.name)
        n.cover({ x: r.x, y: r.y, width: r.canvas.width, height: r.canvas.height })
        n.ctx.clearRect(r.x - n.x, r.y - n.y, r.canvas.width, r.canvas.height)
        n.ctx.drawImage(r.canvas, r.x - n.x, r.y - n.y)
        const siblings = d.siblings(layer)
        const i = siblings.indexOf(layer)
        if (i >= 0) siblings.splice(i, 1, n)
        d.picked = d.picked.map((id) => (id === layer.id ? n.id : id))
      }
    })
    stepDone()
  }

  function cancelJob(): void {
    if (jobId) void ipc.cancelJob(jobId)
    jobId = null
  }

  // ---- text ----------------------------------------------------------------------
  // A text is a layer of its own kind (D-105): the words and where they land,
  // drawn again from the words whenever they change, move or scale.

  /** The topmost visible text layer under a document point (on its turned box, not just its bounds). */
  function textLayerAt(p: { x: number; y: number }): Layer | null {
    if (!doc) return null
    for (const l of doc.walk().reverse()) {
      if (!l.visible || !l.text) continue
      if (p.x < l.x || p.y < l.y || p.x >= l.x + l.width || p.y >= l.y + l.height) continue
      const box = textBox(l.text.data)
      if (insideText(docAffine(l.text, l.x, l.y), box.width, box.height, p)) return l
    }
    return null
  }

  /** Opens the text box: on a text layer to edit it again, or at `p` for a new text. */
  function beginText(p: { x: number; y: number }, layer: Layer | null): void {
    if (!doc) return
    const placed = layer?.text
    if (layer && placed) {
      if (layer.locked) {
        toast(t('editor.layerLocked'))
        return
      }
      textEdit = { ...placed.data, color: [...placed.data.color], m: docAffine(placed, layer.x, layer.y), layer }
      doc.activeId = layer.id
    } else {
      const m = { a: 1, b: 0, c: 0, d: 1, e: Math.round(p.x), f: Math.round(p.y) }
      textEdit = { value: '', font: textFont, size: textSize, color: [...primary], align: textAlign, m, layer: null }
    }
    textColorOpen = false
    fontPreview = null
    requestAnimationFrame(() => textArea?.focus())
    requestRender()
  }

  function cancelText(): void {
    textEdit = null
    fontPreview = null
    requestRender()
  }

  function commitText(): void {
    labeled(t('editor.tool.text'), commitTextNow)
  }

  /** `to` gets a copy of the mask of `from` (a text drawn again keeps its mask). */
  function withMask(from: Layer, to: Layer): Layer {
    if (from.mask) {
      to.mask = newCanvas(from.mask.width, from.mask.height)
      ctx2d(to.mask).drawImage(from.mask, 0, 0)
    }
    return to
  }

  function commitTextNow(): void {
    const te = textEdit
    textEdit = null
    fontPreview = null
    requestRender()
    if (!doc || !te) return
    const d = doc
    const data: TextData = { value: te.value, font: te.font, size: te.size, color: [...te.color], align: te.align }
    const old = te.layer && d.find(te.layer.id) ? te.layer : null
    if (data.value.trim() === '') {
      // An emptied text layer goes away.
      if (old && d.layers.length > 1) {
        ops.deleteLayer(d, history)
        stepDone()
      }
      return
    }
    const was = old?.text ?? null
    if (old && was && JSON.stringify(was.data) === JSON.stringify(data) && sameAffine(docAffine(was, old.x, old.y), te.m)) return
    const auto = (v: string) => v.slice(0, 24).replace(/\s+/g, ' ')
    const wasAuto = old !== null && auto(was?.data.value ?? '') === old.name
    const l = textLayer(old && !wasAuto ? old.name : auto(data.value), data, te.m)
    if (old) {
      // Editing the words keeps the layer's look, style and mask, as in Photoshop.
      withMask(old, carryProps(old, l))
      ops.docEdit(d, history, () => {
        ops.swapLayer(d, old, l)
        d.activeId = l.id
      })
    } else {
      ops.addLayer(d, history, l)
    }
    stepDone()
  }

  function setTextFont(font: string): void {
    textFont = font
    if (textEdit) textEdit.font = font
    textArea?.focus()
  }

  function setTextSize(size: number): void {
    textSize = size
    if (textEdit) textEdit.size = size
  }

  function setTextAlign(align: TextAlign): void {
    textAlign = align
    if (textEdit) textEdit.align = align
    textArea?.focus()
  }

  // ---- pointer -------------------------------------------------------------------

  function sample(p: { x: number; y: number }): Rgb | null {
    if (!doc) return null
    const x = Math.floor(p.x)
    const y = Math.floor(p.y)
    if (x < 0 || y < 0 || x >= doc.width || y >= doc.height) return null
    // The picture as shown, with effect and adjustment layers applied; the
    // full composite only when the shown one is not at hand.
    const d = renderer?.pixel(doc, x, y) ?? ctx2d(doc.composite()).getImageData(x, y, 1, 1).data
    if (d[3] === 0) return null
    return [d[0]!, d[1]!, d[2]!]
  }

  function pick(p: { x: number; y: number }, toSecondary: boolean): void {
    const c = sample(p)
    if (!c) return
    if (toSecondary) secondary = c
    else primary = c
  }

  function onDown(e: PointerEvent): void {
    if (!doc || !screen || busy || gesture) return
    menu = null
    if (textEdit) {
      commitText()
      return
    }
    const p = toDoc(e)
    history.label = t(`editor.tool.${tool}`)
    screen.setPointerCapture(e.pointerId)
    const id = e.pointerId
    // Snap caches belong to one drag; the mouse's pointerId is the same every time.
    moveSnap = null
    rectSnap = null
    snapGuides = null
    if (rawEdit && rawPicking && e.button === 0 && !space) {
      pickRawWhite(p)
      return
    }
    // Camera Raw, and the Layer Style dialog round its frame (author, 3.3.0): the left button pans.
    if (e.button === 1 || space || tool === 'hand' || ((rawEdit || dialog === 'layerStyle') && e.button === 0)) {
      gesture = { kind: 'pan', id, x: e.clientX, y: e.clientY, panX: view.panX, panY: view.panY }
      return
    }
    if (e.button !== 0 || rawEdit || dialog === 'layerStyle') return
    if (deletePicking) {
      pickDeleteColor(p)
      return
    }
    if (replacePicking) {
      pickReplaceColor(p)
      return
    }
    // A click on the empty area round the picture drops the selection. Tools that
    // drag a frame may start there; a plain click with them deselects anyway.
    const framing = ['marquee', 'ellipse', 'lasso', 'polygon', 'magnetic', 'quickSelect', 'crop', 'gradient', 'shape', 'zoom'].includes(tool)
    if (doc.selection && !xform && !framing && (p.x < 0 || p.y < 0 || p.x >= doc.width || p.y >= doc.height)) {
      select(null)
      return
    }
    if (tool === 'zoom') {
      const r = screen.getBoundingClientRect()
      zoomAt(e.altKey ? 1 / 1.6 : 1.6, e.clientX - r.left, e.clientY - r.top)
      return
    }
    if (xform && tool !== 'eyedropper') {
      // Handles and the inside work the box; a ring round it turns it, as in
      // Photoshop. Past the ring the transform is applied and the tool does its
      // own thing: a new selection, a stroke (author, 2026-11-11).
      const at = xformAt(p)
      if (at) {
        if (xform.layer.text && (e.ctrlKey || e.metaKey) && at !== 'move' && at !== 'rotate') toast(t('editor.text.noDistort'))
        gesture = { kind: 'xform', id, handle: at, from: p, start: xform.state, outside: hitHandle(xform.state, p, view.zoom) === null, dragged: false }
        return
      }
      commitTransform()
      // A selection tool makes its own new selection (or, with Shift / Alt,
      // adds to or cuts from this one); any other tool drops it.
      if (!SELECTION_TOOLS.has(tool)) select(null)
    }
    if (tool === 'eyedropper' || ((tool === 'brush' || tool === 'pencil' || tool === 'bucket') && e.altKey)) {
      gesture = { kind: 'pick', id, secondary: tool === 'eyedropper' && e.altKey }
      pick(p, tool === 'eyedropper' && e.altKey)
      return
    }
    switch (tool) {
      case 'brush':
      case 'pencil':
      case 'eraser': {
        const l = paintable()
        if (!l) return
        if (tool === 'eraser' && l.kind !== 'raster' && !l.baked && !l.mask) {
          l.mask = newCanvas(doc.width, doc.height)
          const mg = ctx2d(l.mask)
          mg.fillStyle = '#fff'
          mg.fillRect(0, 0, doc.width, doc.height)
        }
        const s = new Stroke(tool as StrokeKind, l, options, primary, doc.width, doc.height)
        const pressure = e.pointerType === 'pen' ? e.pressure || 0.5 : 1
        if (e.shiftKey && lastPaint) s.to({ ...lastPaint, pressure })
        s.to({ ...p, pressure })
        gesture = { kind: 'stroke', id, stroke: s, scratch: newCanvas(doc.width, doc.height) }
        lastPaint = p
        requestRender()
        return
      }
      case 'smudge':
      case 'blurBrush':
      case 'sharpen':
      case 'clone':
      case 'dodge': {
        if (tool === 'clone' && e.altKey) {
          cloneSource = p
          cloneOffset = null
          requestRender()
          return
        }
        const l = paintable()
        if (!l) return
        if (tool === 'clone') {
          if (!cloneSource) {
            toast(t('editor.cloneNoSource'))
            return
          }
          // Aligned, as Photoshop's default: the offset is set by the first stroke and kept.
          cloneOffset ??= { x: cloneSource.x - p.x, y: cloneSource.y - p.y }
        }
        const before = ops.startPixelEdit(l)
        const img = layerPixels(l)
        const source = tool === 'clone' ? new ImageData(new Uint8ClampedArray(img.data), img.width, img.height) : null
        const smudge = tool === 'smudge' ? createSmudge(img, p.x, p.y, retouch.size) : null
        const g: Extract<Gesture, { kind: 'retouch' }> = { kind: 'retouch', id, layer: l, img, source, before, label: history.label, last: p, carry: 0, smudge, pending: [], pendingIndex: 0, frame: 0, released: false }
        gesture = g
        if (tool !== 'smudge') flushDab(g, retouchDab(g, p.x, p.y))
        return
      }
      case 'twirl':
      case 'bloat': {
        const l = paintable()
        if (!l) return
        const before = ops.startPixelEdit(l)
        const img = layerPixels(l)
        const g: Extract<Gesture, { kind: 'retouch' }> = { kind: 'retouch', id, layer: l, img, source: null, before, label: history.label, last: p, carry: 0, smudge: null, pending: [], pendingIndex: 0, frame: 0, released: false }
        gesture = g
        flushDab(g, retouchDab(g, p.x, p.y))
        // Held still, the brush keeps twisting or swelling, as in Photoshop.
        g.hold = window.setInterval(() => {
          if (gesture !== g || g.released) {
            clearInterval(g.hold)
            return
          }
          flushDab(g, retouchDab(g, g.last.x, g.last.y))
        }, 40)
        return
      }
      case 'marquee':
      case 'ellipse':
      case 'shape':
      case 'gradient':
      case 'crop': {
        const edges = tool === 'crop' ? cropHit(p) : null
        if (edges && cropRect) {
          gesture = { kind: 'cropEdit', id, edges, from: p, start: { ...cropRect } }
          cropStretch = modKey(e)
          return
        }
        const q = tool === 'gradient' || tool === 'crop' || modKey(e) ? p : snapPoint(p)
        gesture = { kind: 'rect', id, tool, x0: q.x, y0: q.y, x1: q.x, y1: q.y, mode: modeFrom(e) }
        return
      }
      case 'lasso':
        gesture = { kind: 'lasso', id, points: [p], mode: modeFrom(e) }
        return
      case 'polygon': {
        if (!polygon) {
          polygon = { points: [p], mode: modeFrom(e) }
        } else {
          const first = polygon.points[0]!
          const near = Math.hypot((first.x - p.x) * view.zoom, (first.y - p.y) * view.zoom) < 8
          if (near || e.detail >= 2) closePolygon()
          else polygon = { ...polygon, points: [...polygon.points, p] }
        }
        requestRender()
        return
      }
      case 'magnetic': {
        if (!magnetic) {
          const src = selectionSource()
          if (!src) return
          const lasso = new MagneticLasso(src, { width: 10, contrast: 0.1, frequency: 57 })
          lasso.start(p.x, p.y)
          magnetic = { lasso, path: lasso.points(), mode: modeFrom(e) }
        } else {
          const first = magnetic.path[0]
          const near = !!first && magnetic.path.length > 2 && Math.hypot((first.x - p.x) * view.zoom, (first.y - p.y) * view.zoom) < 8
          if (near || e.detail >= 2) closeMagnetic()
          else {
            magnetic.lasso.anchor(p.x, p.y)
            magnetic = { ...magnetic, path: magnetic.lasso.points() }
          }
        }
        requestRender()
        return
      }
      case 'quickSelect': {
        if (!quick || quick.result !== doc.selection) {
          const src = quickSource()
          if (!src) return
          quick = { qs: new QuickSelect(src), base: e.shiftKey || selMode === 'add' ? doc.selection : null, result: null }
        }
        const qg: Extract<Gesture, { kind: 'quick' }> = { kind: 'quick', id, points: [p], done: 0, add: !e.altKey && selMode !== 'subtract', before: doc.selection, frame: 0 }
        gesture = qg
        quickStep(qg)
        return
      }
      case 'wand': {
        const src = wandAllLayers ? ctx2d(doc.composite()).getImageData(0, 0, doc.width, doc.height) : doc.layer ? layerPixels(doc.layer) : null
        if (!src) return
        const x = Math.floor(p.x)
        const y = Math.floor(p.y)
        if (x < 0 || y < 0 || x >= doc.width || y >= doc.height) return
        // Subtract and Intersect grow only through what is selected (PhotoCraft, measured on Photoshop).
        const mode = modeFrom(e)
        const within = mode === 'subtract' || mode === 'intersect' ? doc.selection : null
        applySelectionShape(magicWand(src, x, y, { tolerance: wandTolerance, contiguous: wandContiguous, antialias: selAntialias, within }), mode)
        return
      }
      case 'magicEraser': {
        // Photoshop's magic eraser: the wand's area on this layer becomes transparent.
        const l = paintable()
        if (!l) return
        const x = Math.floor(p.x)
        const y = Math.floor(p.y)
        if (x < 0 || y < 0 || x >= doc.width || y >= doc.height) return
        // Sample All Layers finds the area on the picture; Opacity erases part way (as Photoshop).
        const sample = wandAllLayers ? ctx2d(doc.composite()).getImageData(0, 0, doc.width, doc.height) : null
        ops.pixelEdit(doc, history, l, () => {
          const img = layerPixels(l)
          const m = magicWand(sample ?? img, x, y, { tolerance: wandTolerance, contiguous: wandContiguous, antialias: selAntialias })
          const b = maskBounds(m)
          if (!b) return
          const sel = doc!.selection?.data
          const amount = magicEraserOpacity / 100
          for (let yy = b.y; yy < b.y + b.height; yy++) {
            for (let xx = b.x; xx < b.x + b.width; xx++) {
              const i = yy * m.width + xx
              const k = (m.data[i]! / 255) * (sel ? sel[i]! / 255 : 1) * amount
              if (k <= 0) continue
              const a = img.data[i * 4 + 3]! * (1 - k)
              // Fully erased pixels keep no hidden colour.
              if (a < 0.5) img.data.fill(0, i * 4, i * 4 + 4)
              else img.data[i * 4 + 3] = a
            }
          }
          l.ctx.putImageData(img, -l.x, -l.y, b.x, b.y, b.width, b.height)
        })
        stepDone()
        return
      }
      case 'bucket': {
        const l = paintable()
        if (!l) return
        const x = Math.floor(p.x)
        const y = Math.floor(p.y)
        if (x < 0 || y < 0 || x >= doc.width || y >= doc.height) return
        ops.pixelEdit(doc, history, l, () => {
          const img = layerPixels(l)
          const dirty = floodFill(img, x, y, [...primary, 255], {
            tolerance: bucketTolerance,
            contiguous: bucketContiguous,
            antialias: selAntialias,
            opacity: fillOpacity,
            selection: doc!.selection,
          })
          if (dirty) l.ctx.putImageData(img, -l.x, -l.y, dirty.x, dirty.y, dirty.width, dirty.height)
        })
        stepDone()
        return
      }
      case 'move': {
        const l = doc.layer
        if (!l || l.locked) {
          if (l?.locked) toast(t('editor.layerLocked'))
          return
        }
        if (isEffectKind(l) && !l.baked) {
          toast(t('editor.bakeFirst'))
          return
        }
        let float: HTMLCanvasElement | null = null
        // A smart object or a text moves whole: its pixels are not cut out of it.
        const clip = l.kind === 'smart' || l.kind === 'text' ? null : selectionClip()
        if (clip) {
          float = newCanvas(doc.width, doc.height)
          const g = ctx2d(float)
          g.drawImage(l.canvas, l.x, l.y)
          g.globalCompositeOperation = 'destination-in'
          g.drawImage(clip, 0, 0)
        }
        const layers = float ? [] : doc.pickedLayers().filter((x) => !x.locked && !(isEffectKind(x) && !x.baked))
        gesture = { kind: 'move', id, layer: l, x0: p.x, y0: p.y, dx: 0, dy: 0, float, clip, scratch: float ? newCanvas(doc.width, doc.height) : null, layers }
        return
      }
      case 'text':
        // No default: the mousedown would move focus away from the new field.
        e.preventDefault()
        beginText(p, textLayerAt(p))
        return
    }
  }

  function onMove(e: PointerEvent): void {
    if (!doc) return
    const box = screen!.getBoundingClientRect()
    pointerAt = { left: e.clientX - box.left, top: e.clientY - box.top }
    const p = toDoc(e)
    cursor = p
    alt = e.altKey
    overText = tool === 'text' && !textEdit && textLayerAt(p) !== null
    const g = gesture
    if (magnetic && tool === 'magnetic' && !g) {
      magnetic = { ...magnetic, path: magnetic.lasso.move(p.x, p.y) }
    }
    if (tool === 'crop' && !g) cropCursor = cropCursorFor(cropHit(p))
    if (!g || g.id !== e.pointerId) {
      requestRender()
      return
    }
    autoScroll(e)
    if (g.kind === 'quick') {
      g.points.push(p)
      if (!g.frame) g.frame = requestAnimationFrame(() => quickStep(g))
      return
    }
    switch (g.kind) {
      case 'pan':
        view = { ...view, panX: g.panX + e.clientX - g.x, panY: g.panY + e.clientY - g.y }
        break
      case 'pick':
        pick(p, g.secondary)
        break
      case 'stroke': {
        const events = typeof e.getCoalescedEvents === 'function' ? e.getCoalescedEvents() : [e]
        for (const ev of events.length > 0 ? events : [e]) {
          const q = toDoc(ev)
          g.stroke.to({ ...q, pressure: ev.pointerType === 'pen' ? ev.pressure || 0.5 : 1 })
        }
        lastPaint = p
        break
      }
      case 'rect': {
        let x1 = p.x
        let y1 = p.y
        snapGuides = null
        if (e.shiftKey && g.tool !== 'gradient') {
          const s = Math.max(Math.abs(x1 - g.x0), Math.abs(y1 - g.y0))
          x1 = g.x0 + Math.sign(x1 - g.x0 || 1) * s
          y1 = g.y0 + Math.sign(y1 - g.y0 || 1) * s
        } else if (g.tool !== 'gradient' && g.tool !== 'crop' && !modKey(e)) {
          // A frame or a shape being drawn sticks to edges and centres too (author, 2026-11-11).
          const q = snapPoint(p)
          x1 = q.x
          y1 = q.y
        }
        gesture = { ...g, x1, y1 }
        break
      }
      case 'lasso':
        g.points.push(p)
        break
      case 'cropEdit': {
        const r = g.start
        let x0 = r.x
        let y0 = r.y
        let x1 = r.x + r.width
        let y1 = r.y + r.height
        const dx = p.x - g.from.x
        const dy = p.y - g.from.y
        if (g.edges.l) x0 = Math.round(x0 + dx)
        if (g.edges.r) x1 = Math.round(x1 + dx)
        if (g.edges.t) y0 = Math.round(y0 + dy)
        if (g.edges.b) y1 = Math.round(y1 + dy)
        cropRect = { x: Math.min(x0, x1), y: Math.min(y0, y1), width: Math.max(1, Math.abs(x1 - x0)), height: Math.max(1, Math.abs(y1 - y0)) }
        cropStretch = modKey(e)
        break
      }
      case 'move': {
        let dx = Math.round(p.x - g.x0)
        let dy = Math.round(p.y - g.y0)
        snapGuides = null
        const s = modKey(e) || !snapOn ? null : moveSnapping(g)
        if (s) {
          const r = snapMove({ ...s.rect, x: s.rect.x + dx, y: s.rect.y + dy }, s.targets, SNAP_PX / view.zoom, snapKinds)
          dx += Math.round(r.dx)
          dy += Math.round(r.dy)
          if (r.gx !== null || r.gy !== null) snapGuides = { x: r.gx, y: r.gy }
        }
        gesture = { ...g, dx, dy }
        break
      }
      case 'retouch': {
        if (g.released) break
        const step = tool === 'smudge' ? smudgeStep() : isLiquify ? Math.max(1, liquify.size * 0.1) : Math.max(1, retouch.size * 0.25)
        const dx = p.x - g.last.x
        const dy = p.y - g.last.y
        const dist = Math.hypot(dx, dy)
        let walked = step - g.carry
        let dirty: Rect | null = null
        while (walked <= dist) {
          const k = walked / dist
          const x = g.last.x + dx * k
          const y = g.last.y + dy * k
          if (g.smudge) g.pending.push({ x, y })
          else dirty = union(dirty, retouchDab(g, x, y))
          walked += step
        }
        g.carry = dist - (walked - step)
        g.last = p
        if (g.smudge) scheduleSmudge(g)
        else if (dirty) flushDab(g, dirty)
        break
      }
      case 'xform':
        // A few pixels of hand shake on a click must not nudge or turn the box.
        if (!g.dragged && Math.hypot((p.x - g.from.x) * view.zoom, (p.y - g.from.y) * view.zoom) < 3) break
        g.dragged = true
        if (xform) {
          // A text is scaled, turned and skewed but never distorted, as in Photoshop (D-105).
          const mods = { shift: e.shiftKey, alt: e.altKey, ctrl: (e.ctrlKey || e.metaKey) && !xform.gradient && !xform.layer.text }
          let state = dragTransform(g.start, g.handle, g.from, p, mods)
          snapGuides = null
          if (!modKey(e) && snapOn && !xform.gradient && !state.quad) state = snapTransform(g, p, state, mods)
          xform = { ...xform, state }
          if (xform.gradient && xform.gradientBase) {
            const c = { x: state.box.x + state.box.width / 2, y: state.box.y + state.box.height / 2 }
            const moved = { x: state.m.a * c.x + state.m.c * c.y + state.m.e, y: state.m.b * c.x + state.m.d * c.y + state.m.f }
            const value = $state.snapshot(xform.gradientBase)
            value.params = { ...value.params, angle: (xform.gradientBase.params.angle + Math.atan2(state.m.b, state.m.a) * 180 / Math.PI + 3600) % 360, scale: Math.max(10, Math.min(1000, xform.gradientBase.params.scale * Math.max(0.01, Math.hypot(state.m.a, state.m.b)))), center: moved }
            xform.layer.gradientValue = value
            xform.layer.touch()
          }
        }
        break
    }
    requestRender()
  }

  function union(a: Rect | null, b: Rect | null): Rect | null {
    if (!a) return b
    if (!b) return a
    const x = Math.min(a.x, b.x)
    const y = Math.min(a.y, b.y)
    return { x, y, width: Math.max(a.x + a.width, b.x + b.width) - x, height: Math.max(a.y + a.height, b.y + b.height) - y }
  }

  /**
   * Distance between smudge dabs. A dab costs the brush area, so a big brush at
   * one dab a pixel fell far behind the pointer (author, 2026-11-05: two photos,
   * two gradient maps, the finger crawled); at most 25 dabs a brush width.
   */
  function smudgeStep(): number {
    return Math.max(retouch.frequency, retouch.size / 25)
  }

  /** Blur and Sharpen work at a fixed hardness, no slider (author, 2.7.13). */
  const FIXED_HARDNESS = 0.4

  function retouchDab(g: Extract<Gesture, { kind: 'retouch' }>, x: number, y: number): Rect | null {
    const sel = doc?.selection ?? null
    const { size, hardness, strength } = retouch
    switch (tool) {
      case 'smudge': {
        // Fewer, stronger-carrying dabs on a big brush pull the paint as far as
        // the frequency asked for: per pixel the carry fades by the same amount.
        const k = Math.pow(strength, smudgeStep() / Math.max(1, retouch.frequency))
        return g.smudge ? smudgeDab(g.smudge, g.img, x, y, size, hardness, k, sel) : null
      }
      case 'twirl':
        return liquifyDab(g.img, x, y, liquify.size, liquify.strength, 'twirl', liquify.twirlInverse, sel)
      case 'bloat':
        return liquifyDab(g.img, x, y, liquify.size, liquify.strength, 'bloat', liquify.bloatInverse, sel)
      case 'blurBrush':
        return blurDab(g.img, x, y, size, FIXED_HARDNESS, strength, sel)
      case 'sharpen':
        return sharpenDab(g.img, x, y, size, FIXED_HARDNESS, strength, sel)
      case 'clone':
        return g.source && cloneOffset ? cloneDab(g.img, g.source, x, y, cloneOffset.x, cloneOffset.y, size, hardness, strength, sel) : null
      case 'dodge':
        if (toneMode === 'sponge') return spongeDab(g.img, x, y, size, hardness, strength, spongeMode, sel)
        return toneMode === 'dodge' ? dodgeDab(g.img, x, y, size, hardness, strength, toneRange, sel) : burnDab(g.img, x, y, size, hardness, strength, toneRange, sel)
      default:
        return null
    }
  }

  /** Copies the changed part of the working pixels back into the layer. */
  function flushDab(g: Extract<Gesture, { kind: 'retouch' }>, r: Rect | null): void {
    if (!r || r.width <= 0 || r.height <= 0) return
    const l = g.layer
    l.ctx.putImageData(g.img, -l.x, -l.y, r.x, r.y, r.width, r.height)
    l.touch()
    requestRender()
  }

  function scheduleSmudge(g: Extract<Gesture, { kind: 'retouch' }>): void {
    if (g.frame || g.pendingIndex >= g.pending.length) return
    g.frame = requestAnimationFrame(() => {
      g.frame = 0
      // A one-pixel stroke can contain many expensive dabs; yield between batches.
      const start = performance.now()
      let dirty: Rect | null = null
      do {
        const p = g.pending[g.pendingIndex++]!
        dirty = union(dirty, retouchDab(g, p.x, p.y))
      } while (g.pendingIndex < g.pending.length && performance.now() - start < 8)
      flushDab(g, dirty)
      if (g.pendingIndex < g.pending.length) scheduleSmudge(g)
      else {
        g.pending = []
        g.pendingIndex = 0
        if (g.released) finishRetouch(g)
      }
    })
  }

  function finishRetouch(g: Extract<Gesture, { kind: 'retouch' }>): void {
    if (g.hold) clearInterval(g.hold)
    gesture = null
    if (!doc) return
    history.label = g.label
    ops.endPixelEdit(doc, history, g.before)
    stepDone()
    requestRender()
  }

  // ---- free transform ---------------------------------------------------------------

  /**
   * Screen pixels round a free-transform box where a press turns it. The author
   * drew the edge of it on a screenshot (2026-11-11), about this far from the
   * box; further out the transform is applied and the tool works as usual.
   */
  const ROTATE_RING_PX = 120

  const SELECTION_TOOLS = new Set<Tool>(['marquee', 'ellipse', 'lasso', 'polygon', 'magnetic', 'quickSelect', 'wand'])

  /** What a press at p does to the open free transform; null past the ring. */
  function xformAt(p: { x: number; y: number }): Handle | null {
    if (!xform) return null
    const hit = hitHandle(xform.state, p, view.zoom)
    if (hit) return hit
    return distanceToBox(xform.state, p) * view.zoom <= ROTATE_RING_PX ? 'rotate' : null
  }

  /** The part of the open free transform being dragged, or the one a press here would take. */
  const xformOver = $derived.by((): Handle | null => {
    if (!xform || !cursor || tool === 'eyedropper' || tool === 'zoom' || tool === 'hand' || space) return null
    if (gesture) return gesture.kind === 'xform' ? gesture.handle : null
    return xformAt(cursor)
  })
  /** The pointer is over the ring or the turn handle, or turning the box: the arc cursor shows. */
  const rotateCursor = $derived(xformOver === 'rotate')
  /** Over a scale handle, or scaling: the double arrow along it, as in Photoshop (author, 2026-11-29). */
  const scaleCursor = $derived(xform && xformOver && xformOver !== 'rotate' && xformOver !== 'move' ? resizeCursor(xform.state, xformOver) : null)

  // ---- autoscroll -------------------------------------------------------------------
  // Zoomed in, a frame, a selection, a stroke or a dragged layer that reaches the
  // edge of the view carries the view along, as in Photoshop (author, 2026-11-11).

  /** Screen pixels inside the view's edge where scrolling starts. */
  const AUTOSCROLL_EDGE = 24
  /** Fastest scroll, screen pixels a frame. */
  const AUTOSCROLL_MAX = 32

  type ScrollPointer = Pick<PointerEvent, 'clientX' | 'clientY' | 'pointerId' | 'pointerType' | 'pressure' | 'shiftKey' | 'altKey' | 'ctrlKey'>
  let scrollPointer: ScrollPointer | null = null
  let scrollFrame = 0

  /** Signed speed on one axis: faster the further past the edge band the pointer is. */
  function edgeSpeed(at: number, lo: number, hi: number): number {
    if (at < lo + AUTOSCROLL_EDGE) return -Math.min(AUTOSCROLL_MAX, 2 + (lo + AUTOSCROLL_EDGE - at) * 0.35)
    if (at > hi - AUTOSCROLL_EDGE) return Math.min(AUTOSCROLL_MAX, 2 + (at - hi + AUTOSCROLL_EDGE) * 0.35)
    return 0
  }

  /** The pan a step may reach: no further than the scrollbars go, never back from past it. */
  function clampPan(next: number, current: number, axis: { hi: number; range: number }): number {
    const lo = axis.hi - axis.range
    if (next < current) return Math.min(current, Math.max(lo, next))
    if (next > current) return Math.max(current, Math.min(axis.hi, next))
    return current
  }

  function autoScroll(e: ScrollPointer): void {
    const g = gesture
    if (!g || g.kind === 'pan' || g.kind === 'pick') return
    scrollPointer = { clientX: e.clientX, clientY: e.clientY, pointerId: e.pointerId, pointerType: e.pointerType, pressure: e.pressure, shiftKey: e.shiftKey, altKey: e.altKey, ctrlKey: e.ctrlKey }
    if (!scrollFrame) scrollFrame = requestAnimationFrame(autoScrollStep)
  }

  function stopAutoScroll(): void {
    if (scrollFrame) cancelAnimationFrame(scrollFrame)
    scrollFrame = 0
    scrollPointer = null
  }

  function autoScrollStep(): void {
    scrollFrame = 0
    const q = scrollPointer
    const g = gesture
    if (!doc || !screen || !q || !g || g.id !== q.pointerId) return
    const r = screen.getBoundingClientRect()
    const vx = edgeSpeed(q.clientX, r.left, r.right)
    const vy = edgeSpeed(q.clientY, r.top, r.bottom)
    if (!vx && !vy) return
    const panX = clampPan(view.panX - vx, view.panX, hAxis)
    const panY = clampPan(view.panY - vy, view.panY, vAxis)
    if (panX === view.panX && panY === view.panY) return
    view = { ...view, panX, panY }
    // The pointer stands still over a moving picture: the gesture goes on as if it moved.
    onMove(q as PointerEvent)
  }

  function startTransform(): void {
    const active = doc?.layer
    if (!doc || xform || gesture) return
    if (active?.kind === 'gradient' && active.gradientValue) {
      const value = active.gradientValue
      const scale = Math.max(0.1, value.params.scale / 100)
      const box = { x: (doc.width - doc.width * scale) / 2, y: (doc.height - doc.height * scale) / 2, width: doc.width * scale, height: doc.height * scale }
      xform = { layer: active, source: newCanvas(1, 1), clip: null, gradient: true, gradientBase: $state.snapshot(value), state: fromBox(box) }
      xformUndo = []
      xformRedo = []
      requestRender()
      return
    }
    if (active?.kind === 'text' && active.text) {
      if (active.locked) {
        toast(t('editor.layerLocked'))
        return
      }
      // The whole text, drawn again from its words when applied (D-105).
      const source = renderText(active.text.data)
      const box = { x: 0, y: 0, width: source.width, height: source.height }
      xform = { layer: active, source, clip: null, gradient: false, gradientBase: null, state: { box, m: docAffine(active.text, active.x, active.y) } }
      xformUndo = []
      xformRedo = []
      requestRender()
      return
    }
    if (active?.kind === 'smart' && active.smart) {
      if (active.locked) {
        toast(t('editor.layerLocked'))
        return
      }
      // The whole object, drawn from its contents (no pixels are lost, as in Photoshop).
      const c = active.smart.contents
      const q = docQuadOf(active)
      const box = { x: 0, y: 0, width: c.width, height: c.height }
      const m = quadAffine(q, c.width, c.height)
      xform = { layer: active, source: c.picture, clip: null, gradient: false, gradientBase: null, state: isParallelogram(q) ? { box, m } : { box, m, quad: q } }
      xformUndo = []
      xformRedo = []
      requestRender()
      return
    }
    const l = paintable()
    if (!l) return
    polygon = null
    const clip = selectionClip()
    const r = doc.selection ? maskBounds(doc.selection) : contentBounds(l)
    if (!r) {
      toast(t('editor.nothingToTransform'))
      return
    }
    const source = newCanvas(r.width, r.height)
    const g = ctx2d(source)
    g.drawImage(l.canvas, l.x - r.x, l.y - r.y)
    if (clip) {
      g.globalCompositeOperation = 'destination-in'
      g.drawImage(clip, -r.x, -r.y)
    }
    xform = { layer: l, source, clip, gradient: false, gradientBase: null, state: fromBox(r) }
    xformUndo = []
    xformRedo = []
    requestRender()
  }

  function cancelTransform(): void {
    if (xform?.gradient && xform.gradientBase) {
      xform.layer.gradientValue = $state.snapshot(xform.gradientBase)
      xform.layer.touch()
    }
    xform = null
    requestRender()
  }

  /** Ctrl+Z inside a free transform: the last drag goes back; with none left, the transform is dropped. */
  function undoTransformStep(): void {
    if (!xform) return
    const prev = xformUndo.pop()
    if (!prev) {
      cancelTransform()
      return
    }
    xformRedo.push(xform.state)
    xform = { ...xform, state: prev }
    requestRender()
  }

  function redoTransformStep(): void {
    const next = xformRedo.pop()
    if (!xform || !next) return
    xformUndo.push(xform.state)
    xform = { ...xform, state: next }
    requestRender()
  }

  function commitTransform(): void {
    labeled(t('editor.menu.transform'), commitTransformNow)
  }

  function commitTransformNow(): void {
    const x = xform
    xform = null
    if (!doc || !x) return
    if (x.gradient && x.gradientBase) {
      const m = x.state.m
      const center = { x: x.state.box.x + x.state.box.width / 2, y: x.state.box.y + x.state.box.height / 2 }
      const moved = { x: m.a * center.x + m.c * center.y + m.e, y: m.b * center.x + m.d * center.y + m.f }
      const factor = Math.max(0.01, Math.hypot(m.a, m.b))
      const angle = (x.gradientBase.params.angle + Math.atan2(m.b, m.a) * 180 / Math.PI + 3600) % 360
      const value = $state.snapshot(x.gradientBase)
      value.params = { ...value.params, angle, scale: Math.max(10, Math.min(1000, x.gradientBase.params.scale * factor)), center: moved }
      const layer = x.layer
      layer.gradientValue = $state.snapshot(x.gradientBase)
      layer.touch()
      ops.docEdit(doc, history, () => { layer.gradientValue = value; layer.touch() })
      stepDone()
      return
    }
    if (x.layer.text) {
      const n = withMask(x.layer, carryProps(x.layer, textLayer(x.layer.name, x.layer.text.data, x.state.m)))
      ops.docEdit(doc, history, () => ops.swapLayer(doc!, x.layer, n))
      stepDone()
      return
    }
    if (x.layer.smart) {
      const n = placedLayer(x.layer, x.layer.smart.contents, corners(x.state))
      ops.docEdit(doc, history, () => ops.swapLayer(doc!, x.layer, n))
      stepDone()
      return
    }
    const m = x.state.m
    const b = transformedBounds(x.state)
    let selection: Mask | null = doc.selection
    const quad = x.state.quad ?? null
    const box = x.state.box
    if (x.clip) {
      // The selection goes through the same transform.
      const c = newCanvas(doc.width, doc.height)
      const g = ctx2d(c)
      if (quad) {
        const piece = newCanvas(Math.max(1, box.width), Math.max(1, box.height))
        ctx2d(piece).drawImage(x.clip, -box.x, -box.y)
        const warped = warpCanvas(piece, box, quad, { x: 0, y: 0, width: doc.width, height: doc.height })
        if (warped) g.drawImage(warped, 0, 0)
      } else {
        g.setTransform(m.a, m.b, m.c, m.d, m.e, m.f)
        g.drawImage(x.clip, 0, 0)
      }
      const d = g.getImageData(0, 0, doc.width, doc.height).data
      const data = new Uint8ClampedArray(doc.width * doc.height)
      for (let i = 0; i < data.length; i++) data[i] = d[i * 4 + 3]!
      const mask = { width: doc.width, height: doc.height, data }
      selection = isEmpty(mask) ? null : mask
    }
    ops.docEdit(doc, history, () => {
      const l = x.layer
      const n = l.clone(l.name)
      n.locked = l.locked
      if (x.clip) {
        n.ctx.globalCompositeOperation = 'destination-out'
        n.ctx.drawImage(x.clip, -n.x, -n.y)
        n.ctx.globalCompositeOperation = 'source-over'
      } else {
        n.ctx.clearRect(0, 0, n.width, n.height)
      }
      n.cover(b)
      if (quad) {
        // The exact perspective, pixel by pixel.
        const warped = warpCanvas(x.source, box, quad, b)
        if (warped) n.ctx.drawImage(warped, b.x - n.x, b.y - n.y)
      } else {
        n.ctx.save()
        n.ctx.setTransform(m.a, m.b, m.c, m.d, m.e - n.x, m.f - n.y)
        n.ctx.imageSmoothingQuality = 'high'
        n.ctx.drawImage(x.source, x.state.box.x, x.state.box.y)
        n.ctx.restore()
      }
      const siblings = doc!.siblings(l)
      const i = siblings.indexOf(l)
      if (i >= 0) siblings.splice(i, 1, n)
      doc!.selection = selection
    })
    stepDone()
  }

  function onUp(e: PointerEvent): void {
    const g = gesture
    if (!g || g.id !== e.pointerId || !doc) return
    stopAutoScroll()
    if (screen?.hasPointerCapture(e.pointerId)) screen.releasePointerCapture(e.pointerId)
    if (g.kind === 'retouch' && g.smudge) {
      g.released = true
      if (g.pendingIndex === g.pending.length) finishRetouch(g)
      else scheduleSmudge(g)
      return
    }
    gesture = null
    if (g.kind === 'quick') {
      cancelAnimationFrame(g.frame)
      quickStep(g, true)
      // One undo step per stroke, from the selection before it.
      const result = doc.selection
      doc.selection = g.before
      select(result)
      if (quick) quick.result = doc.selection
      return
    }
    switch (g.kind) {
      case 'stroke': {
        const l = g.stroke.layer
        const clip = selectionClip()
        if (g.stroke.dirty()) {
          ops.pixelEdit(doc, history, l, () => {
            l.cover(doc!.bounds())
            const target = l.kind !== 'raster' && !l.baked && l.mask ? ctx2d(l.mask) : l.ctx
            g.stroke.apply(target, l.x, l.y, clip)
            if (l.kind !== 'raster') l.touch()
          })
          stepDone()
        }
        break
      }
      case 'rect':
        finishRect(g)
        break
      case 'lasso':
        if (g.points.length > 2) applySelectionShape(polygonMask(doc.width, doc.height, g.points, selAntialias), g.mode)
        else if (g.mode === 'replace') select(null)
        break
      case 'move':
        finishMove(g)
        break
      case 'retouch':
        finishRetouch(g)
        break
      case 'xform':
        if (xform && xform.state !== g.start) {
          xformUndo.push(g.start)
          xformRedo = []
        } else if (!g.dragged && g.outside) {
          // One click beside the box: the transform is applied and the selection goes,
          // instead of a double-click to apply and a third click to deselect.
          commitTransform()
          select(null)
        }
        break
    }
    requestRender()
  }

  function finishRect(g: Extract<Gesture, { kind: 'rect' }>): void {
    if (!doc) return
    const r: Rect = { x: Math.min(g.x0, g.x1), y: Math.min(g.y0, g.y1), width: Math.abs(g.x1 - g.x0), height: Math.abs(g.y1 - g.y0) }
    const tiny = r.width * view.zoom < 3 && r.height * view.zoom < 3
    if (g.tool === 'crop') {
      cropRect = tiny ? wholeRect() : { x: Math.round(r.x), y: Math.round(r.y), width: Math.max(1, Math.round(r.width)), height: Math.max(1, Math.round(r.height)) }
      cropStretch = false
      return
    }
    if (g.tool === 'marquee' || g.tool === 'ellipse') {
      if (tiny) {
        if (g.mode === 'replace') select(null)
        return
      }
      const snapped: Rect = { x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height) }
      const shape = g.tool === 'marquee' ? rectMask(doc.width, doc.height, snapped, false) : ellipseMask(doc.width, doc.height, r, selAntialias)
      applySelectionShape(shape, g.mode)
      return
    }
    if (tiny) return
    if (g.tool === 'gradient') {
      const l = paintable()
      if (!l) return
      const end = gradientToTransparent ? ([...primary, 0] as [number, number, number, number]) : ([...secondary, 255] as [number, number, number, number])
      ops.pixelEdit(doc, history, l, () => {
        const img = layerPixels(l)
        const dirty = gradientFill(img, { x: g.x0, y: g.y0 }, { x: g.x1, y: g.y1 }, [{ offset: 0, color: [...primary, 255] }, { offset: 1, color: end }], {
          type: gradientType,
          opacity: fillOpacity,
          selection: doc!.selection,
        })
        l.ctx.putImageData(img, -l.x, -l.y, dirty.x, dirty.y, dirty.width, dirty.height)
      })
      stepDone()
      return
    }
    // A shape goes onto a new layer of its own and becomes the selection; until
    // the next click elsewhere its colour, kind, fill and stroke still change it
    // (author, 2.7.13).
    const spec: ShapeSpec = { x0: g.x0, y0: g.y0, x1: g.x1, y1: g.y1 }
    const l = new Layer(ops.uniqueName(doc, t(`editor.shape.${shapeKind}`)), 1, 1, Math.floor(r.x), Math.floor(r.y))
    drawShape(l, spec)
    const key = `shape:${l.id}`
    ops.addLayer(doc, history, l, undefined, shapeMask(l), key)
    liveShape = { layer: l, spec, key, pos: history.position }
    stepDone()
  }

  type ShapeSpec = { x0: number; y0: number; x1: number; y1: number }
  /** The shape just drawn, still open to the colour and the shape options. */
  let liveShape: { layer: Layer; spec: ShapeSpec; key: string; pos: number } | null = null

  /** Draws the shape (as the options stand now) on its layer, replacing what was there. */
  function drawShape(l: Layer, s: ShapeSpec): void {
    const r = { x: Math.min(s.x0, s.x1), y: Math.min(s.y0, s.y1), width: Math.abs(s.x1 - s.x0), height: Math.abs(s.y1 - s.y0) }
    const pad = Math.ceil(shapeStroke) + 2
    l.cover({ x: Math.floor(r.x) - pad, y: Math.floor(r.y) - pad, width: Math.ceil(r.width) + pad * 2, height: Math.ceil(r.height) + pad * 2 })
    const c = l.ctx
    c.save()
    c.setTransform(1, 0, 0, 1, 0, 0)
    c.clearRect(0, 0, l.width, l.height)
    c.translate(-l.x, -l.y)
    c.fillStyle = css(primary)
    c.strokeStyle = css(primary)
    c.lineWidth = shapeStroke
    c.lineCap = 'round'
    c.beginPath()
    if (shapeKind === 'line') {
      c.moveTo(s.x0, s.y0)
      c.lineTo(s.x1, s.y1)
      c.stroke()
    } else {
      if (shapeKind === 'rect') c.rect(r.x, r.y, r.width, r.height)
      else if (shapeKind === 'ellipse') c.ellipse(r.x + r.width / 2, r.y + r.height / 2, r.width / 2, r.height / 2, 0, 0, Math.PI * 2)
      else for (const [i, pt] of shapePoints(shapeKind, r).entries()) (i === 0 ? c.moveTo(pt.x, pt.y) : c.lineTo(pt.x, pt.y))
      c.closePath()
      if (shapeFill) c.fill()
      else c.stroke()
    }
    c.restore()
    l.touch()
  }

  /** The shape's pixels as a selection over the document. */
  function shapeMask(l: Layer): Mask | null {
    const W = doc!.width
    const H = doc!.height
    const m = createMask(W, H)
    const x0 = Math.max(0, l.x)
    const y0 = Math.max(0, l.y)
    const x1 = Math.min(W, l.x + l.width)
    const y1 = Math.min(H, l.y + l.height)
    if (x1 <= x0 || y1 <= y0) return null
    const w = x1 - x0
    const d = l.ctx.getImageData(x0 - l.x, y0 - l.y, w, y1 - y0).data
    for (let y = y0; y < y1; y++) for (let x = 0, p = (y - y0) * w * 4 + 3, i = y * W + x0; x < w; x++, p += 4, i++) m.data[i] = d[p]!
    return isEmpty(m) ? null : m
  }

  // The shape just drawn follows the colour and the shape options; the change
  // joins its undo step (same history key).
  $effect(() => {
    void [primary[0], primary[1], primary[2], shapeKind, shapeFill, shapeStroke]
    untrack(editLiveShape)
  })

  function editLiveShape(): void {
    const s = liveShape
    if (!s || !doc) return
    if (tool !== 'shape' || history.position !== s.pos || history.canRedo || !doc.walk().includes(s.layer)) {
      liveShape = null
      return
    }
    drawShape(s.layer, s.spec)
    const l = s.layer
    ops.docEdit(doc, history, () => (doc!.selection = shapeMask(l)), s.key)
    stepDone()
  }

  /** A press anywhere but the shape options and the colours closes the shape. */
  function closeLiveShape(target: EventTarget | null): void {
    if (liveShape && !(target instanceof Element && target.closest('.options, .color, .swatches'))) liveShape = null
  }

  /** Corners of a triangle (apex up) or a flat-sided hexagon inside the box. */
  function shapePoints(kind: ShapeKind, r: { x: number; y: number; width: number; height: number }): { x: number; y: number }[] {
    if (kind === 'triangle') return [{ x: r.x + r.width / 2, y: r.y }, { x: r.x + r.width, y: r.y + r.height }, { x: r.x, y: r.y + r.height }]
    const q = r.width / 4
    return [
      { x: r.x + q, y: r.y },
      { x: r.x + r.width - q, y: r.y },
      { x: r.x + r.width, y: r.y + r.height / 2 },
      { x: r.x + r.width - q, y: r.y + r.height },
      { x: r.x + q, y: r.y + r.height },
      { x: r.x, y: r.y + r.height / 2 },
    ]
  }

  // ---- snapping (core/snap.ts) ------------------------------------------------------

  /** Guide lines (document coordinates) of the snap that caught, while dragging. */
  let snapGuides = $state.raw<{ x: number | null; y: number | null } | null>(null)
  const contentCache = new WeakMap<Layer, { version: number; x: number; y: number; rect: Rect | null }>()

  /** Where a layer's visible pixels are, in document coordinates. */
  function contentRect(l: Layer): Rect | null {
    if (!doc) return null
    if (l.kind === 'group') {
      const rs = l.children.filter((c) => c.visible).map(contentRect).filter((r): r is Rect => !!r)
      return rs.length ? rs.reduce((a, b) => union(a, b)!) : null
    }
    if (l.kind === 'fill' || l.kind === 'gradient') return doc.bounds()
    if (isEffectKind(l) && !l.baked) return null
    const known = contentCache.get(l)
    if (known && known.version === l.version && known.x === l.x && known.y === l.y) return known.rect
    const b = opaqueBounds(l.canvas)
    const rect = b ? { x: b.x + l.x, y: b.y + l.y, width: b.width, height: b.height } : null
    contentCache.set(l, { version: l.version, x: l.x, y: l.y, rect })
    return rect
  }

  /** The canvas and every other visible layer, as lines to stick to. */
  function snapTargets(skip: Set<Layer>): SnapTargets {
    const rects: Rect[] = doc ? [doc.bounds()] : []
    const walk = (nodes: Layer[]): void => {
      for (const l of nodes) {
        if (!l.visible || skip.has(l)) continue
        if (l.kind === 'group') walk(l.children)
        else {
          const r = contentRect(l)
          if (r) rects.push(r)
        }
      }
    }
    if (doc) walk(doc.layers)
    return targetsFrom(rects, snapKinds)
  }

  /** Settings › Editor: what dragged things stick to; both on unless switched off. */
  const snapKinds = $derived<SnapKinds>({ edges: app.settings?.editor?.snapEdges ?? true, centers: app.settings?.editor?.snapCenters ?? true })
  const snapOn = $derived(snapKinds.edges || snapKinds.centers)

  /** What the frame being drawn may stick to, worked out on its first use. */
  let rectSnap: SnapTargets | null = null

  /** A corner of a frame or shape being drawn, stuck to the nearest line within reach. */
  function snapPoint(p: { x: number; y: number }): { x: number; y: number } {
    if (!snapOn) return p
    rectSnap ??= snapTargets(new Set())
    const s = snapLines([p.x], [p.y], rectSnap, SNAP_PX / view.zoom)
    if (s.gx !== null || s.gy !== null) snapGuides = { x: s.gx, y: s.gy }
    return { x: p.x + s.dx, y: p.y + s.dy }
  }

  /** What a move gesture drags and what it may stick to; worked out on its first move. */
  let moveSnap: { gesture: number; rect: Rect; targets: SnapTargets } | null = null

  function moveSnapping(g: Extract<Gesture, { kind: 'move' }>): { rect: Rect; targets: SnapTargets } | null {
    if (moveSnap?.gesture === g.id) return moveSnap
    moveSnap = null
    const moving = g.float ? [g.layer] : g.layers.length ? g.layers : [g.layer]
    let rect: Rect | null = null
    if (g.float) rect = doc?.selection ? maskBounds(doc.selection) : null
    else for (const l of moving) rect = union(rect, contentRect(l))
    if (!rect) return null
    moveSnap = { gesture: g.id, rect, targets: snapTargets(new Set(moving)) }
    return moveSnap
  }

  let xformSnap: { start: TransformState; targets: SnapTargets } | null = null

  /** Edges of an unturned transform box stick to the canvas and to the other layers. */
  function snapTransform(g: Extract<Gesture, { kind: 'xform' }>, p: { x: number; y: number }, state: TransformState, mods: { shift: boolean; alt: boolean }): TransformState {
    const m = state.m
    if (!xform || Math.abs(m.b) > 1e-9 || Math.abs(m.c) > 1e-9 || g.handle === 'rotate') return state
    if (xformSnap?.start !== g.start) xformSnap = { start: g.start, targets: snapTargets(new Set([xform.layer])) }
    const targets = xformSnap.targets
    const tol = SNAP_PX / view.zoom
    const box = (st: TransformState): Rect => {
      const q = corners(st)
      const x0 = Math.min(...q.map((c) => c.x))
      const y0 = Math.min(...q.map((c) => c.y))
      return { x: x0, y: y0, width: Math.max(...q.map((c) => c.x)) - x0, height: Math.max(...q.map((c) => c.y)) - y0 }
    }
    const r = box(state)
    if (g.handle === 'move') {
      const s = snapMove(r, targets, tol, snapKinds)
      if (s.gx !== null || s.gy !== null) snapGuides = { x: s.gx, y: s.gy }
      return { box: state.box, m: { ...m, e: m.e + s.dx, f: m.f + s.dy } }
    }
    // A resize handle: only the edges it moves stick. The box follows the
    // pointer linearly, so one probe step tells how far to shift the pointer.
    const h = g.handle
    const edgeX = (b: Rect): number => (h.includes('w') ? b.x : b.x + b.width)
    const edgeY = (b: Rect): number => (h.includes('n') ? b.y : b.y + b.height)
    const xs = h.includes('w') || h.includes('e') ? [edgeX(r)] : []
    const ys = h.includes('n') || h.includes('s') ? [edgeY(r)] : []
    const s = snapLines(xs, ys, targets, tol)
    let sx = s.gx !== null
    let sy = s.gy !== null
    if (!sx && !sy) return state
    // A corner keeps the proportions unless Shift is held: one axis decides.
    if (xs.length && ys.length && !mods.shift && sx && sy) {
      if (Math.abs(s.dx) <= Math.abs(s.dy)) sy = false
      else sx = false
    }
    const kx = sx ? edgeX(box(dragTransform(g.start, h, g.from, { x: p.x + 1, y: p.y }, mods))) - edgeX(r) : 0
    const ky = sy ? edgeY(box(dragTransform(g.start, h, g.from, { x: p.x, y: p.y + 1 }, mods))) - edgeY(r) : 0
    const to = { x: p.x + (sx && Math.abs(kx) > 1e-6 ? s.dx / kx : 0), y: p.y + (sy && Math.abs(ky) > 1e-6 ? s.dy / ky : 0) }
    snapGuides = { x: sx ? s.gx : null, y: sy ? s.gy : null }
    return dragTransform(g.start, h, g.from, to, mods)
  }

  function finishMove(g: Extract<Gesture, { kind: 'move' }>): void {
    if (!doc) return
    if (g.dx === 0 && g.dy === 0) return
    const clip = g.clip
    if (!g.float || !clip || !doc.selection) {
      const movedLayers = g.layers.length > 0 ? g.layers : [g.layer]
      ops.moveLayersBy(doc, history, movedLayers, g.dx, g.dy)
      stepDone()
      return
    }
    // Selected pixels: cut from where they were, dropped at the new place;
    // the selection moves with them. One undo step for both.
    const l = g.layer
    const float = g.float
    const moved = shiftMask(doc.selection, g.dx, g.dy)
    ops.docEdit(doc, history, () => {
      const n = l.clone(l.name)
      n.locked = l.locked
      n.cover(doc!.bounds())
      n.cover({ x: g.dx, y: g.dy, width: doc!.width, height: doc!.height })
      n.ctx.save()
      n.ctx.globalCompositeOperation = 'destination-out'
      n.ctx.drawImage(clip, -n.x, -n.y)
      n.ctx.restore()
      n.ctx.drawImage(float, g.dx - n.x, g.dy - n.y)
      const siblings = doc!.siblings(l)
      const i = siblings.indexOf(l)
      if (i >= 0) siblings.splice(i, 1, n)
      doc!.selection = moved
    })
    stepDone()
  }

  function shiftMask(m: Mask, dx: number, dy: number): Mask | null {
    const out = { width: m.width, height: m.height, data: new Uint8ClampedArray(m.data.length) }
    for (let y = 0; y < m.height; y++) {
      const sy = y - dy
      if (sy < 0 || sy >= m.height) continue
      const x0 = Math.max(0, dx)
      const x1 = Math.min(m.width, m.width + dx)
      if (x1 <= x0) continue
      out.data.set(m.data.subarray(sy * m.width + x0 - dx, sy * m.width + x1 - dx), y * m.width + x0)
    }
    return isEmpty(out) ? null : out
  }

  function onDblClick(e: MouseEvent): void {
    if (rawEdit) return
    if (xform) commitTransform()
    else if (cropRect) applyCrop()
    else if (tool === 'polygon') closePolygon()
    else if (tool === 'magnetic') closeMagnetic()
    else if (tool === 'move' || tool === 'text' || SELECTION_TOOLS.has(tool)) {
      // A double-click on a text layer opens it for editing, as in Photoshop;
      // with the move, text and selection tools (2.9.2, author).
      const hit = textLayerAt(toDoc(e))
      if (hit) {
        setTool('text')
        beginText(toDoc(e), hit)
      }
    }
  }

  function closePolygon(): void {
    const pg = polygon
    polygon = null
    if (!doc || !pg) return
    if (pg.points.length > 2) applySelectionShape(polygonMask(doc.width, doc.height, pg.points, selAntialias), pg.mode)
    requestRender()
  }

  /** Pixels the selection tools look at: every layer, or the active one (wand's "All layers"). */
  function selectionSource(): ImageData | null {
    if (!doc) return null
    return wandAllLayers ? ctx2d(doc.composite()).getImageData(0, 0, doc.width, doc.height) : doc.layer ? layerPixels(doc.layer) : null
  }

  /** Quick Selection's reading of the pixels (colours, surroundings), kept while they stay the same. */
  let quickAnalysis: { key: string; analysis: QuickAnalysis } | null = null

  function quickKey(): string {
    if (!doc) return ''
    const one = (l: Layer): string =>
      `${l.id}.${l.version}.${l.visible ? 1 : 0}.${l.opacity}.${l.blend}.${l.x}.${l.y}.${JSON.stringify(l.filterParams)}.${l.gradientValue ? JSON.stringify(l.gradientValue) : ''}` +
      (l.kind === 'group' ? `[${l.children.map(one).join()}]` : '')
    const what = wandAllLayers ? `all:${doc.layers.map(one).join()}` : doc.layer ? one(doc.layer) : ''
    return what && `${doc.width}x${doc.height}:${what}`
  }

  function quickSource(): QuickAnalysis | null {
    const key = quickKey()
    if (!key) return null
    if (quickAnalysis?.key === key) return quickAnalysis.analysis
    const src = selectionSource()
    if (!src) return null
    quickAnalysis = { key, analysis: new QuickAnalysis(src) }
    return quickAnalysis.analysis
  }

  /** Reads the picture while the tool is being picked, so the first stroke starts at once. */
  function warmQuickSelect(): void {
    window.setTimeout(() => {
      if (tool !== 'quickSelect' || gesture) return
      const a = quickSource()
      a?.surroundings(Math.max(2, Math.min(24, Math.round(options.size / 4))))
    }, 50)
  }

  function closeMagnetic(): void {
    const m = magnetic
    magnetic = null
    if (!doc || !m) return
    const pts = m.lasso.close()
    if (pts.length > 2) applySelectionShape(polygonMask(doc.width, doc.height, pts, selAntialias), m.mode)
    requestRender()
  }

  /** Feeds the stroke's new points to Quick Selection and shows the result (no undo step yet). */
  function quickStep(g: Extract<Gesture, { kind: 'quick' }>, final = false): void {
    g.frame = 0
    if (!doc || !quick || (g.done >= g.points.length && !final)) return
    const from = Math.max(0, g.done - 1)
    let m = g.done < g.points.length ? quick.qs.stroke(g.points.slice(from), { size: options.size }, g.add) : quick.qs.mask()
    g.done = g.points.length
    // When the stroke ends its edge is refined once: Auto-Enhance flows it onto
    // the picture's edges, anti-aliasing alone softens the pixel steps.
    const refine = final ? (quickEnhance ? AUTO_ENHANCE : selAntialias ? SOFT_EDGE : null) : null
    if (refine) m = refineMask(quick.qs.image, m, refine)
    const out = quick.base ? combine(quick.base, m, 'add') : m
    doc.selection = isEmpty(out) ? null : out
    doc.rev++
    requestRender()
  }

  function onWheel(e: WheelEvent): void {
    if (!doc || !screen) return
    e.preventDefault()
    // Alt zooms, Ctrl (or Shift) scrolls sideways, the plain wheel scrolls; all
    // 2.5 times gentler than the raw wheel step (author, 2026-11-05).
    // On a Mac the picture follows two fingers on the trackpad one to one.
    const k = IS_MAC ? 1 : 1 / WHEEL_DAMPING
    if (e.altKey) {
      const r = screen.getBoundingClientRect()
      zoomAt(Math.exp(-(e.deltaY || e.deltaX) * 0.0015 * k), e.clientX - r.left, e.clientY - r.top)
    } else if (modKey(e) || e.shiftKey) {
      view = { ...view, panX: view.panX - (e.deltaY || e.deltaX) * k }
    } else {
      view = { ...view, panX: view.panX - e.deltaX * k, panY: view.panY - e.deltaY * k }
    }
    // The pointer stays on the screen while the picture slides under it.
    cursor = toDoc(e)
    requestRender()
  }

  function onPinch(factor: number, clientX: number, clientY: number): void {
    if (!doc || !screen) return
    const r = screen.getBoundingClientRect()
    zoomAt(factor, clientX - r.left, clientY - r.top)
  }

  // ---- keyboard ------------------------------------------------------------------

  const onScreen = screenGuard()

  /** Per palette slot, the item it shows when another slot's tool is in use. */
  let slotPick = $state<string[]>(PALETTE.map((g) => g.items[g.start ?? 0]!.key))
  let flyout = $state<{ slot: number; left: number; top: number } | null>(null)
  let holdTimer = 0
  let held = false

  function itemActive(it: PaletteItem): boolean {
    return tool === it.tool && (!it.shape || shapeKind === it.shape)
  }

  function slotItem(i: number): PaletteItem {
    const g = PALETTE[i]!
    return g.items.find(itemActive) ?? g.items.find((x) => x.key === slotPick[i]) ?? g.items[0]!
  }

  function useItem(i: number, it: PaletteItem): void {
    slotPick[i] = it.key
    if (it.shape) shapeKind = it.shape
    setTool(it.tool)
    flyout = null
  }

  function openFlyout(i: number, el: HTMLElement): void {
    if (PALETTE[i]!.items.length < 2) return
    const r = el.getBoundingClientRect()
    flyout = { slot: i, left: r.right + 4, top: r.top }
  }

  /** Holding the button down opens the group, as in Photoshop. */
  function holdSlot(i: number, e: PointerEvent): void {
    held = false
    if (e.button !== 0 || PALETTE[i]!.items.length < 2) return
    const el = e.currentTarget as HTMLElement
    clearTimeout(holdTimer)
    holdTimer = window.setTimeout(() => {
      held = true
      openFlyout(i, el)
    }, 350)
  }

  function releaseSlot(): void {
    clearTimeout(holdTimer)
  }

  $effect(() => {
    if (!flyout) return
    const close = (e: PointerEvent): void => {
      if (!(e.target as Element | null)?.closest('.tool-fly')) flyout = null
    }
    const esc = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') {
        flyout = null
        e.stopPropagation()
      }
    }
    window.addEventListener('pointerdown', close, true)
    window.addEventListener('keydown', esc, true)
    return () => {
      window.removeEventListener('pointerdown', close, true)
      window.removeEventListener('keydown', esc, true)
    }
  })

  /** A letter picks its slot; Shift+letter steps through the slot's group. */
  function toolKey(k: string, shift: boolean): boolean {
    const combo = shift ? `shift+${k}` : k
    const exact = PALETTE.findIndex((g) => g.letter.toLowerCase() === combo)
    if (exact >= 0) {
      useItem(exact, slotItem(exact))
      return true
    }
    const group = shift ? PALETTE.findIndex((g) => g.letter.toLowerCase() === k) : -1
    if (group >= 0) {
      const items = PALETTE[group]!.items
      const at = items.indexOf(slotItem(group))
      const on = items.some(itemActive)
      useItem(group, on ? items[(at + 1) % items.length]! : items[at]!)
      return true
    }
    const hidden = TOOLS.find((tl) => (tl.id === 'eyedropper' || tl.id === 'clone' || tl.id === 'dodge' || tl.id === 'hand') && tl.key.toLowerCase() === combo)
    if (hidden) setTool(hidden.id)
    return !!hidden
  }

  function setTool(next: Tool): void {
    if (gesture) return
    if (textEdit) commitText()
    if (polygon && next !== 'polygon') polygon = null
    if (magnetic && next !== 'magnetic') magnetic = null
    if (next !== 'quickSelect') quick = null
    else if (tool !== 'quickSelect') warmQuickSelect()
    if (cropRect && next !== 'crop') cropRect = null
    cropCursor = null
    if (next === 'crop' && tool !== 'crop') toolBeforeCrop = tool
    tool = next
    requestRender()
  }

  /** The menu item a shortcut stands for, as a History step name. */
  function keyStepName(e: KeyboardEvent): string | null {
    const name = e.key === 'Delete' ? 'Del' : e.key === 'Backspace' ? 'Backspace' : shortcutKey(e).toUpperCase()
    const combo = [(e.ctrlKey || e.metaKey) && 'Ctrl', e.shiftKey && 'Shift', e.altKey && 'Alt', name].filter(Boolean).join('+')
    for (const m of menus) for (const item of m.items) if (item.key === combo) return stepName(item.label)
    return null
  }

  function onKey(e: KeyboardEvent): void {
    // Every key starts a new user action: steps it makes get its name or none.
    history.label = keyStepName(e)
    // X and D change the colour, typing goes into the shape options: the shape stays open.
    if (liveShape && !isEditable(e.target) && !['x', 'd', 'shift', 'control', 'alt'].includes(e.key.toLowerCase())) liveShape = null
    if (!onScreen() || e.defaultPrevented) return
    // Alt alone is taken: a bare Alt press and release left unhandled puts the
    // window into Windows menu mode, which swallows the wheel until the mouse
    // moves or clicks (author, 2026-11-05: Alt+wheel zoom, then the wheel died).
    if (e.key === 'Alt') {
      alt = true
      requestRender()
      e.preventDefault()
      return
    }
    if (doc && (e.ctrlKey || e.metaKey) && !e.altKey) {
      // Ctrl+W closes the document; with none open it is the tool's tab (App.svelte).
      if (!e.shiftKey && shortcutKey(e) === 'w') {
        e.preventDefault()
        e.stopPropagation()
        if (!e.repeat && tabId !== null) void closeDoc(tabId)
        return
      }
      if (e.key === 'F6') {
        e.preventDefault()
        cycleDoc(e.shiftKey ? -1 : 1)
        return
      }
    }
    // The gradient dialog owns Delete (a stop) and Ctrl+Z / Ctrl+Y (its own steps).
    if (dialog === 'gradient' && (e.key === 'Delete' || e.key === 'Backspace' || ((e.ctrlKey || e.metaKey) && ['z', 'y'].includes(shortcutKey(e))))) return
    // The Layer Style dialog owns Delete (the chosen effect): it must not reach the layers or
    // the pixels behind it.
    if (dialog === 'layerStyle' && (e.key === 'Delete' || e.key === 'Backspace')) return
    if (dialog === 'filter' && (e.ctrlKey || e.metaKey) && ['z', 'y'].includes(shortcutKey(e))) {
      // Inside a filter dialog the knobs are undone, not the picture (and not a number's text).
      stepFilter(shortcutKey(e) === 'z' && !e.shiftKey)
      e.preventDefault()
      return
    }
    if (isEditable(e.target)) {
      // The font list's search field handles its own keys.
      if ((e.target as Element).closest('.ctx-menu')) return
      if (textEdit && e.key === 'Escape') {
        cancelText()
        e.preventDefault()
        e.stopPropagation()
      } else if (textEdit && e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
        commitText()
        e.preventDefault()
      }
      return
    }
    const k = shortcutKey(e)
    const ctrl = e.ctrlKey || e.metaKey
    if (rawEdit) return rawKey(e, k, ctrl)
    if (cropRect && (e.key === 'Enter' || (e.key === 'Escape' && (cropStretch || !isWhole(cropRect)))) && !isEditable(e.target)) {
      if (e.key === 'Enter') applyCrop()
      else resetCrop()
      e.preventDefault()
      e.stopPropagation()
      requestRender()
      return
    }
    if (xform && (e.key === 'Escape' || e.key === 'Enter')) {
      if (e.key === 'Enter') commitTransform()
      else cancelTransform()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    if (e.key === 'Escape') {
      // An open drop-down list, context menu or picker (the Layer Style dialog's
      // contour and pattern pickers, a colour picker) closes itself on Esc; the
      // default is taken so the app does not read it as "back".
      if (document.querySelector('ul.menu[role="listbox"], .ctx-menu, .kind-menu, .layer-style .pop, .color-pop')) {
        e.preventDefault()
        return
      }
      // Esc never leaves the Editor: it drops what is in progress, then the selection.
      e.preventDefault()
      e.stopPropagation()
      if (busy && jobId) cancelJob()
      else if (dialog === 'filter') closeFilter()
      else if (dialog === 'deleteColor' || deletePicking) closeDeleteColor()
      else if (dialog === 'replaceColor' || replacePicking) closeReplaceColor()
      else if (dialog === 'recolor') closeRecolor()
      else if (dialog === 'semiAlpha') closeSemiTransparent()
      else if (dialog === 'layerStyle') cancelLayerStyle()
      else if (dialog) dialog = null
      else if (menu) menu = null
      else if (polygon) polygon = null
      else if (magnetic) magnetic = null
      else if (doc?.selection) select(null)
      requestRender()
      return
    }
    if (!doc) {
      if (ctrl && k === 'n') {
        dialog = 'new'
        e.preventDefault()
      }
      return
    }
    if (e.key === 'Enter' && polygon) {
      closePolygon()
      e.preventDefault()
      return
    }
    if (magnetic && (e.key === 'Enter' || e.key === 'Backspace' || e.key === 'Delete')) {
      if (e.key === 'Enter') closeMagnetic()
      else {
        magnetic.lasso.undoAnchor()
        magnetic = { ...magnetic, path: magnetic.lasso.points() }
        requestRender()
      }
      e.preventDefault()
      return
    }
    if (e.code === 'Space' && !e.repeat) {
      space = true
      e.preventDefault()
      return
    }
    let handled = true
    if (ctrl) {
      if (k === 'z' && e.shiftKey) redo()
      else if (k === 'z') undo()
      else if (k === 'y') redo()
      else if (k === 's' && e.altKey) void saveOut(saveLayers)
      else if (k === 's' && e.shiftKey) void saveOut(saveAs)
      else if (k === 's') void saveDoc()
      else if (k === 'o') void openFile()
      else if (k === 'n' && e.shiftKey) newLayer()
      else if (k === 'n') dialog ??= 'new'
      else if (k === 'a') select(selectAll(doc.width, doc.height))
      else if (k === 'd') select(null)
      else if (k === 'i' && e.shiftKey) {
        if (doc.selection) select(invertMask(doc.selection))
      } else if (k === 'c') void copy(e.shiftKey)
      else if (k === 'x') void cut()
      else if (k === 'j') layerViaCopy()
      else if (k === 't') startTransform()
      else if (k === 'e' && e.shiftKey) void mergeVisibleExact()
      else if (k === 'e') void mergeDownExact()
      else if (k === '0') fit()
      else if (k === '1') actualSize()
      else if (k === '=' || k === '+') zoomAt(1.25)
      else if (k === '-') zoomAt(0.8)
      else if (e.key === 'Backspace') fillSelection(secondary)
      else handled = false
      // Ctrl+V is the app's paste: the files come in through onFiles.
    } else if (e.altKey) {
      if (e.key === 'Backspace') fillSelection(primary)
      else handled = false
    } else if (e.key === 'Delete' || e.key === 'Backspace') {
      // With a selection Del clears its pixels; without one it removes the picked layers.
      if (doc.selection) clearPixels()
      else deletePicked()
    } else if (e.key.startsWith('Arrow') && tool === 'move' && doc.layer && !doc.layer.locked) {
      const step = e.shiftKey ? 10 : 1
      const dx = e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0
      const dy = e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0
      const layers = doc.pickedLayers().filter((l) => !l.locked)
      history.label = t('editor.tool.move')
      ops.moveLayersBy(doc, history, layers, dx, dy, `nudge:${layers.map((l) => l.id).join(',')}`)
      stepDone()
    } else if (k === '[' || k === ']') {
      const o = isLiquify ? liquify : isRetouch ? retouch : options
      const f = k === ']' ? 1.15 : 1 / 1.15
      o.size = Math.max(1, Math.min(2000, Math.round(o.size * f) || 1))
      requestRender()
    } else if (k === 'x') {
      ;[primary, secondary] = [secondary, primary]
    } else if (k === 'd') {
      primary = [0, 0, 0]
      secondary = [255, 255, 255]
    } else {
      handled = toolKey(k, e.shiftKey)
    }
    if (handled) e.preventDefault()
  }

  function onKeyUp(e: KeyboardEvent): void {
    if (e.code === 'Space') space = false
    if (e.key === 'Alt') {
      alt = false
      requestRender()
    }
    if (e.key === 'Alt' && onScreen()) e.preventDefault()
  }

  // ---- lifecycle -------------------------------------------------------------------

  onMount(() => {
    void add(takePending(), true)
    ipc
      .editorFonts()
      .then((list) => {
        if (list.length > 0) fonts = list
      })
      .catch(() => {})
    // Opened (Ctrl+O, Home, Explorer) or dropped on the tabs: documents. Dropped or pasted on the picture: layers.
    const off = onFiles((files, at, how) => void add(files, how === 'pick' || how === 'sent' || (how === 'drop' && !!at && onStrip(at))))
    // Closing the Editor's tab drops every picture (D-070): ask.
    const offClose = onCloseTool(leaveDocs)
    const ants = setInterval(() => {
      if (doc?.selection && onScreen()) {
        antsPhase = (antsPhase + 1) % 8
        requestRender()
      }
    }, 140)
    return () => {
      off()
      offClose()
      clearInterval(ants)
      if (raf) cancelAnimationFrame(raf)
      if (gesture?.kind === 'retouch' && gesture.frame) cancelAnimationFrame(gesture.frame)
    }
  })

  $effect(() => {
    if (!screen) return
    const r = new Renderer(screen, runEffect, requestRender, runStyle)
    renderer = r
    const ro = new ResizeObserver(() => requestRender())
    ro.observe(screen)
    // The GPU process restarted (out of video memory or a driver reset): every
    // accelerated canvas came back empty. Kept pictures are dropped so the
    // view is rebuilt from the layers instead of showing blanks.
    const lost = (): void => {
      r.cache.clear()
      clearScratch()
    }
    const restored = (): void => {
      lost()
      toast(t('editor.gpuReset'))
      requestRender()
    }
    screen.addEventListener('contextlost', lost)
    screen.addEventListener('contextrestored', restored)
    return () => {
      ro.disconnect()
      screen?.removeEventListener('contextlost', lost)
      screen?.removeEventListener('contextrestored', restored)
    }
  })

  $effect(() => {
    void doc?.rev
    void doc?.layers.length
    requestRender()
  })

  const statusText = $derived.by(() => {
    if (!doc) return ''
    const parts = [`${doc.width} × ${doc.height} px`, `${Math.round(view.zoom * 1000) / 10}%`]
    if (cursor) parts.push(`${Math.floor(cursor.x)}, ${Math.floor(cursor.y)}`)
    return parts.join(' · ')
  })
  const menus: { id: string; items: { label: string; key?: string; run: () => void; disabled?: boolean; sep?: boolean }[] }[] = $derived([
    {
      id: 'file',
      items: [
        { label: t('editor.menu.new'), key: 'Ctrl+N', run: () => (dialog = 'new') },
        { label: t('editor.menu.open'), key: 'Ctrl+O', run: () => void openFile() },
        { label: t('editor.menu.save'), key: 'Ctrl+S', run: () => void saveDoc(), disabled: !doc },
        { label: t('editor.menu.saveAs'), key: 'Ctrl+Shift+S', run: () => void saveOut(saveAs), disabled: !doc },
        { label: t('editor.menu.saveProject'), key: 'Ctrl+Alt+S', run: () => void saveOut(saveLayers), disabled: !doc },
      ],
    },
    {
      id: 'edit',
      items: [
        { label: t('editor.menu.undo'), key: 'Ctrl+Z', run: undo, disabled: !canUndo },
        { label: t('editor.menu.redo'), key: 'Ctrl+Y', run: redo, disabled: !canRedo },
        { sep: true, label: t('editor.menu.cut'), key: 'Ctrl+X', run: () => void cut(), disabled: !doc },
        { label: t('editor.menu.copy'), key: 'Ctrl+C', run: () => void copy(false), disabled: !doc },
        { label: t('editor.menu.copyMerged'), key: 'Ctrl+Shift+C', run: () => void copy(true), disabled: !doc },
        { label: t('editor.menu.paste'), key: 'Ctrl+V', run: () => void pasteFromMenu(), disabled: !doc },
        { sep: true, label: t('editor.menu.transform'), key: 'Ctrl+T', run: startTransform, disabled: !doc },
        { label: t('editor.menu.clear'), key: 'Del', run: clearPixels, disabled: !doc },
        { label: t('editor.menu.fillPrimary'), key: 'Alt+Backspace', run: () => fillSelection(primary), disabled: !doc },
        { label: t('editor.menu.fillSecondary'), key: 'Ctrl+Backspace', run: () => fillSelection(secondary), disabled: !doc },
      ],
    },
    {
      id: 'image',
      items: [
        { label: t('editor.menu.imageSize'), run: () => openSizeDialog('imageSize'), disabled: !doc },
        { label: t('editor.menu.canvasSize'), run: () => openSizeDialog('canvasSize'), disabled: !doc },
        { label: t('editor.menu.crop'), run: cropToSelection, disabled: !doc?.selection, sep: true },
        { label: t('editor.menu.rotateCw'), run: () => layerEdit((l) => rotateLayer(l, 1)), disabled: !doc },
        { label: t('editor.menu.rotateCcw'), run: () => layerEdit((l) => rotateLayer(l, 3)), disabled: !doc },
        { label: t('editor.menu.rotate180'), run: () => layerEdit((l) => rotateLayer(l, 2)), disabled: !doc },
        { sep: true, label: t('editor.menu.flipH'), run: () => layerEdit((l) => flipLayer(l, true)), disabled: !doc },
        { label: t('editor.menu.flipV'), run: () => layerEdit((l) => flipLayer(l, false)), disabled: !doc },
        { sep: true, label: t('editor.menu.deleteColor'), run: startDeleteColor, disabled: !doc },
        { label: t('editor.menu.replaceColor'), run: startReplaceColor, disabled: !doc },
        { label: t('editor.menu.recolor'), run: startRecolor, disabled: !doc },
        { label: t('editor.menu.removeSemiTransparent') + '…', run: startSemiTransparent, disabled: !doc },
        // Adjustments live under Image, as in Photoshop; Rust does them like the filters.
        ...FILTERS.filter((f) => f.group === 'adjust').map((f, i) => ({
          label: t(`editor.filter.${f.kind}`) + (f.params.length > 0 ? '…' : ''),
          run: () => openFilter(f),
          disabled: !doc,
          sep: i === 0,
        })),
      ],
    },
    {
      id: 'layer',
      items: [
        { label: t('editor.menu.newLayer'), key: 'Ctrl+Shift+N', run: newLayer, disabled: !doc },
        { label: t('editor.menu.viaCopy'), key: 'Ctrl+J', run: layerViaCopy, disabled: !doc },
        { label: t('editor.menu.deleteLayer'), run: () => doc && (ops.deleteLayer(doc, history), stepDone()), disabled: !doc || doc.layers.length < 2 },
        { sep: true, label: t('editor.menu.mergeDown'), key: 'Ctrl+E', run: () => void mergeDownExact(), disabled: !doc || !doc.layer || doc.siblings(doc.layer).indexOf(doc.layer) === 0 },
        { label: t('editor.menu.mergeVisible'), key: 'Ctrl+Shift+E', run: () => void mergeVisibleExact(), disabled: !doc },
        { label: t('editor.menu.flatten'), run: () => void flattenExact(), disabled: !doc },
        { sep: true, label: t('editor.fx.menu'), run: () => doc?.layer && openLayerStyle(doc.layer), disabled: !styleable(doc?.layer) },
        { label: t('editor.fx.copy'), run: copyLayerStyle, disabled: !doc?.layer?.style },
        { label: t('editor.fx.paste'), run: pasteLayerStyle, disabled: !doc },
        { label: t('editor.fx.clear'), run: clearLayerStyle, disabled: !doc?.layer?.style },
        { label: t('editor.fx.rasterize'), run: () => void rasterizeLayerStyle(), disabled: !styleActive(doc?.layer?.style) },
        { sep: true, label: t('editor.smart.convert'), run: () => void convertSmart(), disabled: !doc },
        { label: t('editor.smart.edit'), run: () => doc?.layer && enterContents(doc.layer), disabled: doc?.layer?.kind !== 'smart' },
        { label: t('editor.smart.rasterize'), run: rasterize, disabled: doc?.layer?.kind !== 'smart' },
        { label: t('editor.text.toLayer'), run: rasterize, disabled: doc?.layer?.kind !== 'text' && !textEdit },
      ],
    },
    {
      id: 'select',
      items: [
        { label: t('editor.menu.all'), key: 'Ctrl+A', run: () => doc && select(selectAll(doc.width, doc.height)), disabled: !doc },
        { label: t('editor.menu.deselect'), key: 'Ctrl+D', run: () => select(null), disabled: !doc?.selection },
        { label: t('editor.menu.inverse'), key: 'Ctrl+Shift+I', run: () => doc?.selection && select(invertMask(doc.selection)), disabled: !doc?.selection },
        { sep: true, label: t('editor.menu.feather'), run: () => ((dlgAmount = 4), (dialog = 'feather')), disabled: !doc?.selection },
        { label: t('editor.menu.grow'), run: () => ((dlgAmount = 4), (dialog = 'grow')), disabled: !doc?.selection },
        { label: t('editor.menu.shrink'), run: () => ((dlgAmount = 4), (dialog = 'shrink')), disabled: !doc?.selection },
      ],
    },
    {
      id: 'filter',
      items: [
        { label: t('editor.menu.cameraRaw'), run: () => startCameraRaw(), disabled: !doc },
        ...FILTERS.filter((f) => f.group !== 'adjust').map((f, i, all) => ({
          label: t(`editor.filter.${f.kind}`) + (f.params.length > 0 ? '…' : ''),
          run: () => openFilter(f),
          disabled: !doc,
          sep: i === 0 || all[i - 1]!.group !== f.group,
        })),
      ],
    },
    {
      id: 'view',
      items: [
        { label: t('editor.menu.fit'), key: 'Ctrl+0', run: fit, disabled: !doc },
        { label: t('editor.menu.actual'), key: 'Ctrl+1', run: actualSize, disabled: !doc },
        { label: t('editor.menu.zoomIn'), key: 'Ctrl++', run: () => zoomAt(1.25), disabled: !doc },
        { label: t('editor.menu.zoomOut'), key: 'Ctrl+-', run: () => zoomAt(0.8), disabled: !doc },
      ],
    },
  ])

  /** Bounds of the selection, document pixels. */
  const selBounds = $derived(doc?.selection ? maskBounds(doc.selection) : null)
  /** The small bar under the selection (Deselect · Invert), kept inside the canvas area. */
  const selBar = $derived.by(() => {
    const b = selBounds
    if (!b || !doc || gesture || xform || textEdit || dialog || cropRect || polygon) return null
    const BAR_W = selBarW || 140
    const BAR_H = 40
    let left = view.panX + (b.x + b.width / 2) * view.zoom - BAR_W / 2
    let top = view.panY + (b.y + b.height) * view.zoom + 8
    // No room under it: above it; no room there either: inside, at the bottom.
    if (top + BAR_H > viewH - 28) top = view.panY + b.y * view.zoom - BAR_H - 8
    if (top < 4) top = viewH - BAR_H - 28
    left = Math.max(4, Math.min(viewW - BAR_W - 4, left))
    return { left, top }
  })
  const textScreen = $derived(textEdit ? { left: view.panX + textEdit.m.e * view.zoom, top: view.panY + textEdit.m.f * view.zoom } : null)
  /** A text scaled or turned before is typed scaled or turned (D-105); its options bar stays upright under it. */
  const textTurn = $derived(textEdit ? linearCss(textEdit.m) : 'none')
  const textBar = $derived(textEdit ? barShift(textEdit.m, textBoxW, textBoxH) : { x: 0, y: 0 })
  /**
   * The font the text box shows: the one under the pointer in a font list, else its own.
   * The shorthand carries the line height of renderText: without it the inline `font`
   * resets it to the font's own, so the box grew and shrank with every font hovered
   * and pushed the options bar (and the open list) under the pointer (3.4.3, author).
   */
  const textFace = $derived(textEdit ? `${textEdit.size * view.zoom}px/1.25 "${fontPreview ?? textEdit.font}"` : '')
</script>

<svelte:window onkeydowncapture={onKey} onkeyup={onKeyUp} onblur={() => (liveShape = null)} onpointerdowncapture={(e) => ((history.label = null), closeLiveShape(e.target))} onpointerdown={(e) => {
  const target = e.target as HTMLElement
  if (menu && !target.closest('.menubar')) menu = null
  // A press anywhere but the text box, its tool options or the canvas (which handles it) places the text.
  if (textEdit && !target.closest('.text-box, .options, .screen')) commitText()
}} />

{#snippet range(label: string, value: number, min: number, max: number, step: number, set: (v: number) => void, unit = '', settle?: () => void, track?: string)}
  <label class="opt">
    <span class="label">{label}</span>
    <input type="range" class:painted={!!track} style:--track={track} {min} {max} {step} {value} oninput={(e) => set(Number(e.currentTarget.value))} onchange={() => settle?.()} />
    <input
      class="num field"
      type="number"
      {min}
      {max}
      {step}
      {value}
      onchange={(e) => {
        set(Math.min(max, Math.max(min, Number(e.currentTarget.value) || min)))
        settle?.()
      }}
    />
    {#if unit}<span class="muted">{unit}</span>{/if}
  </label>
{/snippet}

{#snippet check(label: string, value: boolean, set: (v: boolean) => void, settle?: () => void)}
  <label class="opt check"><input type="checkbox" checked={value} onchange={(e) => (set(e.currentTarget.checked), settle?.())} />{label}</label>
{/snippet}

<div class="editor" bind:this={stage}>
  <!-- menus and tool options -->
  <header
    class="top plate beam-b"
    use:rustField={{
      seed: 5101,
      targets: '.menubar, .doc-tabs .tab, .add-doc, .options .btn, .options .led-key, .options .field, .options input[type=range], .options .trigger, .options .font-picker',
      clean: '.options .label, .options .hint, .options .muted, .options .check',
      edges: [0.6, 0.85, 1, 0.9],
      edgeReach: 9,
      reach: 12,
      soft: 0.7,
      // More rust over the open iron and a few runs (3.0.0, author: "too
      // much plain iron, break it up with rust").
      stains: 1,
      floor: 0.12,
      drips: 0.08,
      blend: true,
      // Rust fades into the iron, no hard rim (2.7.6, author).
      smooth: 3,
    }}
  >
    <div class="menu-row">
      <nav class="menubar">
        {#each menus as m (m.id)}
          <div class="menu-root">
            <button class="led-key wide menu-btn" inert={!!rawEdit && m.id !== 'view'} aria-expanded={menu === m.id} onclick={() => (menu = menu === m.id ? null : m.id)} onpointerenter={() => menu && (menu = m.id)}>
              {t(`editor.menu.${m.id}`)}
            </button>
            {#if menu === m.id}
              <div class="menu girder-frame"><ul class="plate menu-list" use:rustField={{ seed: seedOf(m.id) + 77, edges: [1, 0.9, 0.95, 0.9], edgeReach: 11, stains: 0.45, clean: '.item > span' }}>
                {#each m.items as item (item.label)}
                  <li class:sep={item.sep}>
                    <button class="item plate-item" disabled={item.disabled} onclick={() => {
                      menu = null
                      history.label = stepName(item.label)
                      item.run()
                    }}>
                      <span>{item.label}</span>{#if item.key}<span class="muted key">{keyLabel(item.key)}</span>{/if}
                    </button>
                  </li>
                {/each}
              </ul></div>
            {/if}
          </div>
        {/each}
      </nav>
      {#if tabs.length > 0}
        <!-- The open pictures (D-104), in the same strip as the open tools above. -->
        <div class="doc-tabs" bind:this={tabStrip}>
          <TabStrip
            items={docTabs}
            current={tabId === null ? undefined : String(tabId)}
            label={t('editor.tabs')}
            closeLabel={t('tabs.close')}
            waiting={docHeld}
            onPick={(id) => pickDoc(Number(id))}
            onClose={(id) => void closeDoc(Number(id))}
            onMove={(id, before) => moveDoc(Number(id), before === null ? null : Number(before))}
          />
          <button class="add-doc well" inert={docHeld} title="{t('editor.menu.new')} ({keyLabel('Ctrl+N')})" aria-label={t('editor.menu.new')} onclick={() => (dialog = 'new')}>
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M5 1v8M1 5h8" stroke="currentColor" stroke-width="2" /></svg>
          </button>
        </div>
      {/if}
    </div>
    <div class="options" inert={!!rawEdit}>
      {#if tool === 'crop'}
        <span class="muted hint">{t('editor.cropHint')}</span>
        {#if cropRect}
          <span class="muted">{cropRect.width} × {cropRect.height}{cropStretch ? ` · ${t('editor.cropStretch')}` : ''}</span>
          {#if cropStretch || !isWhole(cropRect)}
            <button class="btn" onclick={resetCrop}>{t('action.cancel')}</button>
            <button class="btn primary" onclick={applyCrop}>{t('editor.crop')}</button>
          {/if}
        {/if}
      {:else if xform}
        <span class="muted hint">{t('editor.transformHint')}</span>
        <button class="btn" onclick={cancelTransform}>{t('action.cancel')}</button>
        <button class="btn primary" onclick={commitTransform}>{t('editor.apply')}</button>
      {:else if isLiquify}
        {@render range(t('editor.opt.size'), liquify.size, 1, 1000, 1, (v) => (liquify.size = v), 'px')}
        {@render range(t('editor.opt.strength'), Math.round(liquify.strength * 100), 1, 100, 1, (v) => (liquify.strength = v / 100), '%')}
        {#if tool === 'twirl'}
          {@render check(t('editor.opt.inverse'), liquify.twirlInverse, (v) => (liquify.twirlInverse = v))}
        {:else}
          {@render check(t('editor.opt.inverse'), liquify.bloatInverse, (v) => (liquify.bloatInverse = v))}
        {/if}
      {:else if isRetouch}
        {#if tool === 'dodge'}
          <div class="segments" role="group" aria-label={t('editor.opt.mode')}>
            {#each ['dodge', 'burn', 'sponge'] as const as m (m)}
              <button class="btn" aria-pressed={toneMode === m} onclick={() => (toneMode = m)}>{t(`editor.retouch.${m}`)}</button>
            {/each}
          </div>
          {#if toneMode === 'sponge'}
            <Dropdown value={spongeMode} label={t('editor.opt.mode')} options={[{ value: 'desaturate', label: t('editor.retouch.desaturate') }, { value: 'saturate', label: t('editor.retouch.saturate') }]} onChange={(v) => (spongeMode = v)} />
          {:else}
            <Dropdown value={toneRange} label={t('editor.opt.range')} options={(['shadows', 'midtones', 'highlights'] as const).map((r) => ({ value: r, label: t(`editor.retouch.${r}`) }))} onChange={(v) => (toneRange = v)} />
          {/if}
        {/if}
        {@render range(t('editor.opt.size'), retouch.size, 1, 1000, 1, (v) => (retouch.size = v), 'px')}
        {#if tool !== 'blurBrush' && tool !== 'sharpen'}
          {@render range(t('editor.opt.hardness'), Math.round(retouch.hardness * 100), 0, 100, 1, (v) => (retouch.hardness = v / 100), '%')}
        {/if}
        {@render range(t('editor.opt.strength'), Math.round(retouch.strength * 100), 1, 100, 1, (v) => (retouch.strength = v / 100), '%')}
        {#if tool === 'smudge'}
          {@render range(t('editor.opt.frequency'), retouch.frequency, 1, 100, 1, (v) => (retouch.frequency = v), 'px')}
        {/if}
        {#if tool === 'clone'}<span class="muted hint">{t('editor.cloneHint')}</span>{/if}
      {:else if tool === 'brush' || tool === 'pencil' || tool === 'eraser'}
        {@render range(t('editor.opt.size'), options.size, 1, 1000, 1, (v) => (options.size = v), 'px')}
        {#if tool !== 'pencil' && !(tool === 'eraser' && eraser.hardEraser)}
          {@render range(t('editor.opt.hardness'), Math.round(options.hardness * 100), 0, 100, 1, (v) => (options.hardness = v / 100), '%')}
        {/if}
        {@render range(t('editor.opt.opacity'), Math.round(options.opacity * 100), 1, 100, 1, (v) => (options.opacity = v / 100), '%')}
        {#if tool !== 'pencil'}
          {@render range(t('editor.opt.flow'), Math.round(options.flow * 100), 1, 100, 1, (v) => (options.flow = v / 100), '%')}
        {/if}
        {#if tool === 'eraser'}
          {@render check(t('editor.opt.hardEraser'), eraser.hardEraser, (v) => (eraser.hardEraser = v))}
        {/if}
      {:else if tool === 'marquee' || tool === 'ellipse' || tool === 'lasso' || tool === 'polygon' || tool === 'magnetic' || tool === 'wand' || tool === 'quickSelect'}
        <div class="segments" role="group" aria-label={t('editor.opt.selMode')}>
          {#each ['replace', 'add', 'subtract', 'intersect'] as const as m (m)}
            <button class="btn" aria-pressed={selMode === m} title={t(`editor.sel.${m}Tip`)} onclick={() => (selMode = m)}>{t(`editor.sel.${m}`)}</button>
          {/each}
        </div>
        {#if tool !== 'marquee'}{@render check(t('editor.opt.antialias'), selAntialias, (v) => (selAntialias = v))}{/if}
        {#if tool === 'wand'}
          {@render range(t('editor.opt.tolerance'), wandTolerance, 0, 255, 1, (v) => (wandTolerance = v))}
          {@render check(t('editor.opt.contiguous'), wandContiguous, (v) => (wandContiguous = v))}
          {@render check(t('editor.opt.allLayers'), wandAllLayers, (v) => (wandAllLayers = v))}
        {/if}
        {#if tool === 'quickSelect'}
          {@render range(t('editor.opt.size'), options.size, 1, 1000, 1, (v) => (options.size = v), 'px')}
          {@render check(t('editor.opt.allLayers'), wandAllLayers, (v) => (wandAllLayers = v))}
          {@render check(t('editor.opt.autoEnhance'), quickEnhance, (v) => (quickEnhance = v))}
        {/if}
        {#if tool === 'magnetic'}{@render check(t('editor.opt.allLayers'), wandAllLayers, (v) => (wandAllLayers = v))}{/if}
        {#if tool === 'polygon'}<span class="muted hint">{t('editor.polygonHint')}</span>{/if}
        {#if tool === 'magnetic'}<span class="muted hint">{t('editor.magneticHint')}</span>{/if}
      {:else if tool === 'magicEraser'}
        {@render range(t('editor.opt.tolerance'), wandTolerance, 0, 255, 1, (v) => (wandTolerance = v))}
        {@render range(t('editor.opt.opacity'), magicEraserOpacity, 1, 100, 1, (v) => (magicEraserOpacity = v), '%')}
        {@render check(t('editor.opt.contiguous'), wandContiguous, (v) => (wandContiguous = v))}
        {@render check(t('editor.opt.antialias'), selAntialias, (v) => (selAntialias = v))}
        {@render check(t('editor.opt.allLayers'), wandAllLayers, (v) => (wandAllLayers = v))}
      {:else if tool === 'bucket'}
        {@render range(t('editor.opt.tolerance'), bucketTolerance, 0, 255, 1, (v) => (bucketTolerance = v))}
        {@render range(t('editor.opt.opacity'), Math.round(fillOpacity * 100), 1, 100, 1, (v) => (fillOpacity = v / 100), '%')}
        {@render check(t('editor.opt.contiguous'), bucketContiguous, (v) => (bucketContiguous = v))}
        {@render check(t('editor.opt.antialias'), selAntialias, (v) => (selAntialias = v))}
      {:else if tool === 'gradient'}
        <Dropdown value={gradientType} label={t('editor.opt.gradientType')} options={[{ value: 'linear', label: t('editor.opt.linear') }, { value: 'radial', label: t('editor.opt.radial') }]} onChange={(v) => (gradientType = v)} />
        {@render range(t('editor.opt.opacity'), Math.round(fillOpacity * 100), 1, 100, 1, (v) => (fillOpacity = v / 100), '%')}
        {@render check(t('editor.opt.toTransparent'), gradientToTransparent, (v) => (gradientToTransparent = v))}
      {:else if tool === 'text'}
        <FontPicker value={textEdit?.font ?? textFont} {fonts} floating onPick={setTextFont} onPreview={(f) => (fontPreview = f)} />
        {@render range(t('editor.opt.size'), textEdit?.size ?? textSize, 4, 500, 1, setTextSize, 'px')}
        <button class="btn" disabled={doc?.layer?.kind !== 'text' && !textEdit} title={t('editor.text.toLayerTip')} onclick={rasterize}>{t('editor.text.toLayer')}</button>
      {:else if tool === 'shape'}
        <div class="segments" role="group" aria-label={t('editor.opt.shape')}>
          {#each ['rect', 'triangle', 'ellipse', 'line', 'hexagon'] as const as s (s)}
            <button class="led-key wide menu-btn" aria-pressed={shapeKind === s} onclick={() => (shapeKind = s)}>{t(`editor.shape.${s}`)}</button>
          {/each}
        </div>
        {#if shapeKind !== 'line'}{@render check(t('editor.opt.fill'), shapeFill, (v) => (shapeFill = v))}{/if}
        {#if shapeKind === 'line' || !shapeFill}
          {@render range(t('editor.opt.stroke'), shapeStroke, 1, 200, 1, (v) => (shapeStroke = v), 'px')}
        {/if}
      {:else if tool === 'eyedropper'}
        <span class="muted hint">{t('editor.eyedropperHint')}</span>
      {:else if tool === 'move'}
        <span class="muted hint">{t('editor.moveHint')}</span>
      {/if}
    </div>
  </header>

  <!-- tools -->
  <!-- The keys stand on badly rusted iron, the rust thickest round each key
       and in the corners (2.6.1, author: "super rusty iron under the keys"). -->
  <aside
    class="tools plate beam-r"
    inert={!!rawEdit}
    bind:clientHeight={toolsH}
    style:--key-space={keySpace}
    use:rustField={{ seed: 5301, targets: '.tool-btn, .swatches, .foot', edges: [0.9, 0.9, 0.9, 0.9], edgeReach: 10, reach: 14, halo: 1.2, soft: 1, stains: 1, floor: 0.22, drips: 0.14, blend: true }}
  >
    {#each PALETTE as g, i (g.letter)}
      {@const it = slotItem(i)}
      <button
        class="tool-btn led-key"
        class:grouped={g.items.length > 1}
        aria-pressed={itemActive(it)}
        aria-haspopup={g.items.length > 1 ? 'menu' : undefined}
        title="{t(it.label)} ({g.letter})"
        onclick={() => {
          if (held) held = false
          else useItem(i, it)
        }}
        oncontextmenu={(e) => {
          e.preventDefault()
          openFlyout(i, e.currentTarget)
        }}
        onpointerdown={(e) => holdSlot(i, e)}
        onpointerup={releaseSlot}
        onpointerleave={releaseSlot}
      >
        <Icon d={it.icon} size={18} />
      </button>
    {/each}
    <div class="swatches" title={t('editor.swatchesTip')}>
      <button class="swatch secondary" style:background={hex(secondary)} aria-label={t('editor.secondary')} aria-pressed={editing === 'secondary'} onclick={() => (editing = 'secondary')}></button>
      <button class="swatch primary" style:background={hex(primary)} aria-label={t('editor.primary')} aria-pressed={editing === 'primary'} onclick={() => (editing = 'primary')}></button>
    </div>
    <!-- Down the empty end of a tall column: a bolted vent and a strip of
         hazard tape (3.0.0, author: "add rust and bits so it is not boring").
         Shown only where the keys leave room for it. -->
    {#if footRoom > 150}
      <div class="foot" aria-hidden="true">
        <span class="tape"></span>
        <span class="vent-box"><span class="vent-slots"></span></span>
        <span class="tape"></span>
      </div>
    {/if}
  </aside>

  {#if flyout}
    {@const slot = flyout.slot}
    <div class="tool-fly girder-frame" role="menu" use:floating={{ x: flyout.left, y: flyout.top }}>
      <div class="fly-plate plate" use:rustField={{ seed: 5200 + slot * 7, edges: [1, 0.9, 0.95, 0.9], edgeReach: 11, stains: 0.45, clean: '.fly-name, .fly-key' }}>
        {#each PALETTE[slot]!.items as it (it.key)}
          <button class="fly-item plate-item" role="menuitemradio" aria-checked={itemActive(it)} onclick={() => useItem(slot, it)}>
            <span class="led" class:on={itemActive(it)} aria-hidden="true"></span>
            <Icon d={it.icon} size={16} />
            <span class="fly-name">{t(it.label)}</span>
            <span class="fly-key">{PALETTE[slot]!.letter}</span>
          </button>
        {/each}
      </div>
    </div>
  {/if}

  <!-- canvas -->
  <main class="viewport well" bind:clientWidth={viewW} bind:clientHeight={viewH}>
    {#if !doc}
      <div class="empty">
        <EmptyIntake />
        <button class="btn primary" onclick={() => (dialog = 'new')}>{t('editor.menu.new')}</button>
      </div>
    {/if}
    <canvas
      bind:this={screen}
      class="screen"
      class:hidden={!doc}
      class:panning={space || tool === 'hand' || gesture?.kind === 'pan'}
      class:cross={tool !== 'move' && tool !== 'hand' && tool !== 'zoom' && !space && !ring}
      class:ringed={!!ring}
      class:zoom={tool === 'zoom' && !alt}
      class:zoom-out={tool === 'zoom' && alt}
      class:texty={overText}
      class:dragging={gesture?.kind === 'move'}
      style:cursor={rawEdit ? (rawPicking ? PICK_CURSOR : gesture?.kind === 'pan' ? 'grabbing' : 'grab') : picking ? PICK_CURSOR : rotateCursor ? 'none' : scaleCursor ? scaleCursor : tool === 'crop' ? (gesture?.kind === 'cropEdit' ? cropCursorFor(gesture.edges) : cropCursor) : null}
      onpointerdown={onDown}
      onpointermove={onMove}
      onpointerup={onUp}
      onpointercancel={onUp}
      onpointerleave={() => {
        cursor = null
        pointerAt = null
        requestRender()
      }}
      onwheel={onWheel}
      use:pinch={onPinch}
      ondblclick={onDblClick}
    ></canvas>
    {#if ring}
      <div class="brush-ring" style:left="{ring.left}px" style:top="{ring.top}px" style:width="{ring.d}px" style:height="{ring.d}px"></div>
    {/if}
    {#if pickAt}
      <div class="pick-swatch well" style:left="{pickAt.left + 18}px" style:top="{pickAt.top - 46}px">
        <span class="pick-chip" style:background={pickAt.color ? hex(pickAt.color) : 'transparent'}></span>
        <span class="pick-hex">{pickAt.color ? hex(pickAt.color).toUpperCase() : '—'}</span>
      </div>
    {/if}
    {#if doc}
      <div class="hscroll" bind:this={hScroll} bind:clientWidth={hTrack} onscroll={onHScroll}>
        <div style:width="{hTrack + hAxis.range}px" style:height="1px"></div>
      </div>
      <div class="vscroll" bind:this={vScroll} bind:clientHeight={vTrack} onscroll={onVScroll}>
        <div style:height="{vTrack + vAxis.range}px" style:width="1px"></div>
      </div>
      <div class="scroll-corner"></div>
    {/if}
    {#if textEdit && textScreen}
      <div class="text-box" style:left="{textScreen.left}px" style:top="{textScreen.top}px">
        <textarea
          bind:this={textArea}
          class="text-edit"
          bind:offsetWidth={textBoxW}
          bind:offsetHeight={textBoxH}
          style:transform={textTurn}
          style:font={textFace}
          style:color={hex(textEdit.color)}
          style:text-align={textEdit.align}
          spellcheck="false"
          bind:value={textEdit.value}
        ></textarea>
        <!-- Pressing a control here must not take the caret out of the text. -->
        <div
          class="text-pop iron-frame"
          style:translate="{textBar.x}px {textBar.y}px"
          role="toolbar"
          tabindex="-1"
          aria-label={t('editor.text.options')}
          onpointerdown={(e) => {
            if (!(e.target as Element).closest('input')) e.preventDefault()
          }}
        >
          <div class="well text-row">
            <button
              class="btn swatch-btn"
              style:background={hex(textEdit.color)}
              title={t('editor.text.color')}
              aria-label={t('editor.text.color')}
              aria-pressed={textColorOpen}
              onclick={() => (textColorOpen = !textColorOpen)}
            ></button>
            <FontPicker value={textEdit.font} {fonts} onPick={setTextFont} onPreview={(f) => (fontPreview = f)} />
            <input
              class="field num"
              type="number"
              min="4"
              max="500"
              title={t('editor.opt.size')}
              value={textEdit.size}
              onchange={(e) => setTextSize(Math.min(500, Math.max(4, Number(e.currentTarget.value) || 4)))}
            />
            <span class="muted">px</span>
            <div class="segments" role="group" aria-label={t('editor.text.align')}>
              {#each ['left', 'center', 'right'] as const as a (a)}
                <button class="btn align-btn" aria-pressed={textEdit.align === a} title={t(`editor.text.${a}`)} aria-label={t(`editor.text.${a}`)} onclick={() => setTextAlign(a)}>
                  <Icon d={ALIGN_ICONS[a]} size={14} />
                </button>
              {/each}
            </div>
          </div>
          {#if textColorOpen}
            <div class="text-color"><ColorField bind:color={textEdit.color} /></div>
          {/if}
        </div>
      </div>
    {/if}
    {#if selBar}
      <div class="sel-bar iron-frame" bind:offsetWidth={selBarW} style:left="{selBar.left}px" style:top="{selBar.top}px">
        <div class="well sel-row">
          <button class="btn ghost" onclick={() => select(null)}>{t('editor.menu.deselect')}</button>
          <button class="btn ghost" onclick={() => doc?.selection && select(invertMask(doc.selection))}>{t('editor.menu.inverse')}</button>
        </div>
      </div>
    {/if}
    {#if doc}
      <!-- History: a rusty tab as tall as the history at the right edge of the
           canvas; a click slides the history out and the tab rides along on
           its left edge (2.6.8, 2.7.3, author). -->
    <section class="history-dock" style:display={rawEdit ? 'none' : null} class:open={historyOpen} aria-label={t('editor.history.title')}>
      <button
        class="history-strip"
        title={historyOpen ? t('editor.history.fold') : t('editor.history.title')}
        aria-label={historyOpen ? t('editor.history.fold') : t('editor.history.title')}
        aria-expanded={historyOpen}
        use:rustField={{ seed: 5402, edges: [1, 0.2, 0.35, 0.2], edgeReach: 5, stains: 0.8, drips: 2.5, dripLength: 4, blend: true }}
        onclick={toggleHistory}
      >
        <span class="strip-arrow" aria-hidden="true"></span>
      </button>
      <div class="history-slide" inert={!historyOpen}>
        <div class="history-panel">
          <div class="history-head plate">
            <h3 class="stamp">{t('editor.history.title')}</h3>
          </div>
          <ol class="well history-list">
            <li>
              <button class="history-row" aria-current={historyAt === 0 ? 'step' : undefined} onclick={() => goToStep(0)}>
                <Icon d={HISTORY_STEP_ICON} size={16} /><span>{doc.name}</span>
              </button>
            </li>
            {#each historyRows as row, i (i)}
              <li>
                <button class="history-row" class:undone={i + 1 > historyAt} aria-current={historyAt === i + 1 ? 'step' : undefined} onclick={() => goToStep(i + 1)}>
                  <Icon d={row.icon} size={16} /><span>{row.label}</span>
                </button>
              </li>
            {/each}
          </ol>
        </div>
      </div>
    </section>
    {/if}
    {#if busy}
      <div class="busy plate"><SawSpinner />{busy}{#if jobId}<button class="btn ghost" onclick={cancelJob}>{t('action.cancel')}</button>{/if}</div>
    {/if}
    {#if doc}
      <footer class="status muted">
        {statusText}
      </footer>
    {/if}
  </main>

  <!-- colors and layers -->
  <aside
    class="side plate rusted beam-l"
    bind:clientHeight={sideH}
    use:rustField={{ seed: 5503, targets: '.color, .layer-actions', edges: [0.5, 0.8, 1, 0.6], edgeReach: 9, reach: 10, halo: 0.9, soft: 0.8, stains: 1, floor: 0.12, drips: 0.1, blend: true, smooth: 2 }}
  >
    {#if rawEdit}
      <CameraRawPanel
        values={rawValues}
        curves={rawCurves}
        off={rawOff}
        histogram={rawHist}
        curveHistogram={rawCurveHist}
        picking={rawPicking}
        before={rawBefore}
        canApply={!rawEdit.created || rawChanged}
        onSet={setRaw}
        onCurve={setRawCurve}
        onSettle={settleRaw}
        onToggle={toggleRawSection}
        onAuto={() => { const engine = rawEditing(); if (engine) setRawMany(engine.autoTone()) }}
        onWhite={setRawWhite}
        onPick={() => (rawPicking = !rawPicking)}
        onBefore={(hold) => { rawBefore = hold; showRaw() }}
        onReset={() => { rawOff = new Set(); rawValues = rawDefaults(); rawCurves = linearCurves(); settleRaw(); showRaw() }}
        onCancel={cancelRaw}
        onApply={applyRaw}
      />
    {:else}
    <div class="color" bind:clientHeight={colorH}>
      {#if editing === 'primary'}
        <ColorField bind:color={primary} squareHeight={squareH} />
      {:else}
        <ColorField bind:color={secondary} squareHeight={squareH} />
      {/if}
    </div>
    {/if}
    {#if doc && !rawEdit}
            <LayersPanel {doc} {history} onChange={stepDone} beforeChange={commitPending} onCreateCameraRaw={() => startCameraRaw()} onCreateFilter={createFilterLayer} onCreateFill={() => openFill()} onCreateGradient={createGradient} onEditLayer={editLayer} onMerge={() => void mergePickedExact()} onConvertSmart={() => void convertSmart()} onRasterize={rasterize} onLayerStyle={openLayerStyle} onSetStyle={setLayerStyle} onCopyStyle={copyLayerStyle} onPasteStyle={pasteLayerStyle} onClearStyle={clearLayerStyle} />
    {/if}
  </aside>

  {#if dialog}
    <div
      class="scrim"
      class:clear={dialog === 'filter' || dialog === 'deleteColor' || dialog === 'replaceColor' || dialog === 'recolor' || dialog === 'grow' || dialog === 'shrink' || dialog === 'semiAlpha' || dialog === 'layerStyle'}
      class:picker={dialog === 'deleteColor' || dialog === 'replaceColor' || dialog === 'recolor'}
      class:viewing={dialog === 'layerStyle'}
      class:grabbing={dialog === 'layerStyle' && gesture?.kind === 'pan'}
      role="presentation"
      onwheel={(e) => {
        // Round the Layer Style dialog the wheel moves and zooms the view as on the canvas
        // (author, 3.3.0: "навестись на рабочую зону и скейлить камеру и двигать как захочу").
        if (dialog === 'layerStyle' && e.target === e.currentTarget) onWheel(e)
      }}
      onpointerdown={(e) =>
        e.target === e.currentTarget &&
        (dialog === 'filter'
          ? closeFilter()
          : dialog === 'deleteColor'
            ? pickDeleteColor(toDoc(e))
            : dialog === 'replaceColor'
              ? pickReplaceColor(toDoc(e))
              : dialog === 'recolor'
                ? pickRecolorGroup(toDoc(e))
                : dialog === 'semiAlpha'
                  ? closeSemiTransparent()
                  : dialog === 'layerStyle'
                    ? onDown(e)
                    : (dialog = null))}
    >
      <div
        class="dialog plate rusted foundry-dialog"
        class:gradient-dialog={dialog === 'gradient'}
        class:replace-dialog={dialog === 'replaceColor' || dialog === 'recolor'}
        class:new-dialog={dialog === 'new'}
        class:style-dialog={dialog === 'layerStyle'}
        role="dialog"
        aria-modal="true"
        use:draggableDialog={dialog}
        use:rustFieldIf={dialog === 'gradient' ? GRADIENT_RUST : null}
        style={rustStyle(seedOf(`editor-dialog-${dialog}`), 2)}
        style:left={dialogPosition?.kind === dialog ? `${dialogPosition.x}px` : dialog === 'replaceColor' || dialog === 'recolor' ? 'calc(100% - var(--beam))' : '50%'}
        style:top={dialogPosition?.kind === dialog ? `${dialogPosition.y}px` : '50%'}
        style:transform={dialogPosition?.kind === dialog ? 'none' : dialog === 'replaceColor' || dialog === 'recolor' ? 'translate(-100%, -50%)' : 'translate(-50%, -50%)'}
      >
        {#if dialog === 'layerStyle' && styleLayer}
          <h3 class="stamp">{t('editor.fx.title')} · {styleLayer.name}</h3>
          <LayerStylePanel
            style={styleDraft}
            blend={styleBlend}
            opacity={styleOpacity}
            light={styleLight}
            page={stylePage}
            preview={stylePreview}
            onStyle={(next) => { styleDraft = next; showStyleDraft() }}
            onBlend={(next) => { styleBlend = next; showStyleDraft() }}
            onOpacity={(next) => { styleOpacity = next; showStyleDraft() }}
            onLight={(next) => { styleLight = next; showStyleDraft() }}
            onPage={(next) => (stylePage = next)}
            onPreview={(on) => { stylePreview = on; showStyleDraft() }}
            onOk={commitLayerStyle}
            onCancel={cancelLayerStyle}
          />
        {:else if dialog === 'new'}
          <h3 class="stamp">{t('editor.menu.new')}</h3>
          <div class="new-top">
            <div class="new-preview" aria-hidden="true">
              <div
                class="new-sheet"
                class:clear={dlgBackground === 'transparent'}
                style:width={`${newSheet.w}px`}
                style:height={`${newSheet.h}px`}
                style:background-color={dlgBackground === 'secondary' ? hex(secondary) : undefined}
              ></div>
            </div>
            <div class="new-fields">
              <label class="row"><span class="label">{t('editor.width')}</span><input class="field" type="number" min="1" max="30000" value={dlgWidth} oninput={(e) => setDlgWidth(Number(e.currentTarget.value))} /></label>
              <label class="row"><span class="label">{t('editor.height')}</span><input class="field" type="number" min="1" max="30000" value={dlgHeight} oninput={(e) => setDlgHeight(Number(e.currentTarget.value))} /></label>
              {@render check(t('editor.keepRatio'), newKeep, setNewKeep)}
            </div>
          </div>
          <div class="new-scale">
            <span class="label muted small">{dlgWidth > 0 && dlgHeight > 0 ? ratioText(Math.round(dlgWidth), Math.round(dlgHeight)) : ''}</span>
            <button class="btn small" title={t('editor.halveTip')} onclick={() => scaleNew(0.5)}>÷2</button>
            <button class="btn small" title={t('editor.doubleTip')} onclick={() => scaleNew(2)}>×2</button>
          </div>
          <div class="presets" role="group" aria-label={t('editor.presets')}>
            {#each NEW_PRESETS as p (`${p.w}x${p.h}`)}
              <button class="btn preset" aria-pressed={dlgWidth === p.w && dlgHeight === p.h} onclick={() => pickNewPreset(p)}>
                <span class="dims">{p.w} × {p.h}</span>
                <span class="tag">{ratioText(p.w, p.h)} · {t(`editor.preset.${p.name}`)}</span>
              </button>
            {/each}
          </div>
          <div class="row">
            <span class="label">{t('editor.backgroundFill')}</span>
            <Dropdown value={dlgBackground} label={t('editor.backgroundFill')} options={[
              { value: 'white', label: t('editor.bg.white') },
              { value: 'transparent', label: t('editor.bg.transparent') },
              { value: 'secondary', label: t('editor.bg.secondary') },
            ]} onChange={(v) => (dlgBackground = v)} />
          </div>
          <div class="actions"><button class="btn" onclick={() => (dialog = null)}>{t('action.cancel')}</button><button class="btn primary" onclick={newDocument}>{t('editor.create')}</button></div>
        {:else if dialog === 'imageSize' || dialog === 'canvasSize'}
          <h3 class="stamp">{t(`editor.menu.${dialog}`)}</h3>
          <label class="row"><span class="label">{t('editor.width')}</span><input class="field" type="number" min="1" max="30000" value={dlgWidth} oninput={(e) => setDlgWidth(Number(e.currentTarget.value))} /></label>
          <label class="row"><span class="label">{t('editor.height')}</span><input class="field" type="number" min="1" max="30000" value={dlgHeight} oninput={(e) => setDlgHeight(Number(e.currentTarget.value))} /></label>
          {#if dialog === 'imageSize'}
            {@render check(t('editor.keepRatio'), dlgKeep, (v) => (dlgKeep = v))}
            {@render check(t('editor.smooth'), dlgSmooth, (v) => (dlgSmooth = v))}
          {:else}
            <p class="muted small">{t('editor.canvasSizeHint')}</p>
          {/if}
          <div class="actions"><button class="btn" onclick={() => (dialog = null)}>{t('action.cancel')}</button><button class="btn primary" onclick={dialog === 'imageSize' ? imageSize : canvasSize}>{t('editor.apply')}</button></div>
        {:else if dialog === 'semiAlpha'}
          <h3 class="stamp">{t('editor.menu.removeSemiTransparent')}</h3>
          <div class="knobs">
            {@render range(t('editor.semiThreshold'), semiThreshold, 0, 100, 1, (v) => (semiThreshold = v), '%')}
          </div>
          <div class="actions"><button class="btn" onclick={closeSemiTransparent}>{t('action.cancel')}</button><button class="btn primary" onclick={applySemiTransparent}>{t('editor.apply')}</button></div>
        {:else if dialog === 'grow' || dialog === 'shrink'}
          {@const kind = dialog}
          <h3 class="stamp">{t(`editor.menu.${kind}`)}</h3>
          <div class="knobs">
            {@render range(t('editor.amountPx'), dlgAmount, 1, 200, 1, (v) => (dlgAmount = v))}
          </div>
          <div class="actions"><button class="btn" onclick={() => (dialog = null)}>{t('action.cancel')}</button><button class="btn primary" onclick={() => modifySelection(kind, dlgAmount)}>{t('editor.apply')}</button></div>
        {:else if dialog === 'feather'}
          {@const kind = dialog}
          <h3 class="stamp">{t(`editor.menu.${kind}`)}</h3>
          <label class="row"><span class="label">{t('editor.amountPx')}</span><input class="field" type="number" min="1" max="500" bind:value={dlgAmount} /></label>
          <div class="actions"><button class="btn" onclick={() => (dialog = null)}>{t('action.cancel')}</button><button class="btn primary" onclick={() => modifySelection(kind, dlgAmount)}>{t('editor.apply')}</button></div>
        {:else if dialog === 'filter' && filterDef}
          <h3 class="stamp">{t(`editor.filter.${filterDef.kind}`)}</h3>
          <div class="knobs">
            {#each filterDef.params as p (p.key)}
              {#if p.type === 'number' && p.dial}
                <div class="dial-row">
                  {@render range(t(`editor.param.${p.key}`), Number(filterValues[p.key] ?? p.value), p.min, p.max, p.step, (v) => setFilterValue(p.key, v), '', settleFilter, p.track)}
                  <AngleDial value={Number(filterValues[p.key] ?? p.value)} label={t(`editor.param.${p.key}`)} onChange={(v) => setFilterValue(p.key, v)} onSettle={settleFilter} />
                </div>
              {:else if p.type === 'number'}
                {@render range(t(`editor.param.${p.key}`), Number(filterValues[p.key] ?? p.value), p.min, p.max, p.step, (v) => setFilterValue(p.key, v), '', settleFilter, p.track)}
              {:else if p.type === 'choice'}
                <div class="opt">
                  <span class="label">{t(`editor.param.${p.key}`)}</span>
                  <Dropdown value={String(filterValues[p.key] ?? p.value)} label={t(`editor.param.${p.key}`)} options={p.options.map((o, i) => ({ value: String(i), label: t(`editor.param.${p.key}.${o}`) }))} onChange={(v) => (setFilterValue(p.key, Number(v)), settleFilter())} />
                </div>
              {:else}
                {@render check(t(`editor.param.${p.key}`), Boolean(filterValues[p.key] ?? p.value), (v) => setFilterValue(p.key, v), settleFilter)}
              {/if}
            {/each}
          </div>
          <div class="actions"><button class="btn" onclick={closeFilter}>{t('action.cancel')}</button><button class="btn primary" onclick={() => void runFilter()}>{t('editor.apply')}</button></div>
        {:else if dialog === 'deleteColor'}
          <h3 class="stamp">{t('editor.menu.deleteColor')}</h3>
          <div class="opt">
            <span class="label">{t('editor.deleteColor.color')}</span>
            <span class="del-swatch" style:background={delColor ? hex(delColor) : null}></span>
          </div>
          <p class="muted small">{t('editor.deleteColor.hint')}</p>
          <div class="knobs">
            {@render range(t('editor.opt.tolerance'), delTolerance, 0, 255, 1, (v) => ((delTolerance = v), previewDeleteColor()))}
          </div>
          <div class="actions"><button class="btn" onclick={closeDeleteColor}>{t('action.cancel')}</button><button class="btn primary" onclick={applyDeleteColor}>{t('editor.apply')}</button></div>
        {:else if dialog === 'replaceColor'}
          <h3 class="stamp">{t('editor.menu.replaceColor')}</h3>
          <div class="opt">
            <span class="label">{t('editor.replaceColor.from')}</span>
            <span class="del-swatch" style:background={repFrom ? hex(repFrom) : null}></span>
            <span class="label">{t('editor.replaceColor.to')}</span>
            <span class="del-swatch" style:background={hex(repTo)}></span>
          </div>
          <div class="knobs">
            {@render range(t('editor.opt.tolerance'), repTolerance, 0, 255, 1, (v) => (repTolerance = v))}
            {@render range(t('editor.replaceColor.shades'), repShades, 0, 100, 1, (v) => (repShades = v))}
          </div>
          <ColorField bind:color={repTo} squareHeight={110} />
          <div class="actions"><button class="btn" onclick={closeReplaceColor}>{t('action.cancel')}</button><button class="btn primary" onclick={applyReplaceColor}>{t('editor.apply')}</button></div>
        {:else if dialog === 'recolor' && recolorer}
          {@const engine = recolorer}
          <h3 class="stamp">{t('editor.menu.recolor')}</h3>
          <div class="knobs">
            {@render range(t('editor.recolor.groups'), recCount, 1, engine.maxGroups, 1, setRecolorCount)}
          </div>
          <RecolorGroups groups={recGroups} targets={recTargets} selected={recSelected} rampAfter={(g) => engine.rampAfter(g, recOptions())} onTarget={setRecolorTarget} onSelect={(g) => (recSelected = g)} onFocus={(g) => (recFocus = g)} />
          <div class="knobs">
            {@render range(t('editor.replaceColor.shades'), recShades, 0, 100, 1, (v) => (recShades = v))}
          </div>
          {#if engine.exact}
            {@render check(t('editor.recolor.keepPalette'), recKeep, (v) => (recKeep = v))}
          {:else}
            <p class="muted small">{t('editor.recolor.manyColors', { count: EXACT_COLORS })}</p>
          {/if}
          <div class="actions"><button class="btn" onclick={closeRecolor}>{t('action.cancel')}</button><button class="btn primary" disabled={!recTargets.some(Boolean)} onclick={applyRecolor}>{t('editor.apply')}</button></div>
        {:else if dialog === 'fill'}
          <h3 class="stamp">{t('editor.newFill')}</h3>
          <ColorField bind:color={fillColorValue} />
          <div class="actions"><button class="btn" onclick={() => finishFill(true)}>{t('action.cancel')}</button><button class="btn primary" onclick={() => finishFill()}>{t('editor.apply')}</button></div>
        {:else if dialog === 'gradient' && gradientValue}
          <h3 class="stamp">{t(gradientLayer?.kind === 'gradientMap' ? 'editor.gradientMapTip' : 'editor.gradientTip')}</h3>
          <GradientEditor value={gradientValue} onChange={(next) => { gradientValue = next; if (gradientLayer) { gradientLayer.gradientValue = $state.snapshot(next); gradientLayer.touch(); requestRender() } }} mode={gradientLayer?.kind === 'gradientMap' ? 'map' : 'fill'} />
          <div class="actions"><button class="btn" onclick={() => finishGradient(true)}>{t('action.cancel')}</button><button class="btn primary" onclick={() => finishGradient()}>{t('editor.apply')}</button></div>
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .editor {
    position: relative;
    display: grid;
    grid-template-columns: 58px minmax(0, 1fr) 280px;
    grid-template-rows: auto minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }

  /* Above the canvas and the panels: its menus drop over them, and the rust
     canvas makes the header a stacking context of its own. */
  .top {
    position: relative;
    /* The menus drop from here over the canvas: above its History dock (7). */
    z-index: 8;
    grid-column: 1 / -1;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px 8px 6px;
  }

  .menu-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .doc-tabs {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    align-self: stretch;
    min-width: 0;
  }

  /* Only as wide as its tabs: the + stands right after the last one. */
  .doc-tabs > :global(.tabs) {
    flex: 0 1 auto;
  }

  .add-doc {
    display: grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    color: var(--hazard);
    cursor: default;
  }

  .add-doc:hover {
    color: var(--text-bright);
  }

  .add-doc:focus-visible {
    outline: 1px solid var(--lcd-text);
    outline-offset: -2px;
  }

  :global(:root[data-design='simple']) .add-doc {
    border-radius: var(--r-sm);
    color: var(--accent);
  }

  /* The menus are a bank of steel keys sunk in a groove along the plate
     (2.5.6, author: "style these buttons better, in the program's style").
     A key brightens and its lamp glows under the pointer; the open menu's
     key stays pressed in with its lamp on. */
  .menubar {
    display: flex;
    flex: none;
    gap: 3px;
    padding: 3px;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .menu-root {
    position: relative;
  }

  /* Yellow keys like the rest of the Editor; the key itself comes from
     .led-key in global.css (as .btn.primary since 3.0.0). */
  .menu-btn {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 10px 0 11px;
    font-size: var(--fs-sm);
    font-weight: 700;
    letter-spacing: 0.04em;
  }

  /* Open menu: the key stays pressed in. */
  .menu-btn[aria-expanded='true'] {
    background: var(--tx-noise) 0 0 / 128px 128px, #d9aa1c;
    box-shadow:
      inset 1px 1px 0 #6e5408,
      inset -1px -1px 0 #ffe27a,
      0 0 0 1px rgb(0 0 0 / 0.42);
  }

  .menu-btn[aria-expanded='true'],
  .menu-btn[aria-pressed='true'],
  .menu-btn:active {
    padding: 1px 9px 0 12px;
  }

  .menu {
    position: absolute;
    z-index: 30;
    top: 100%;
    left: -3px;
    /* As wide as its longest item (longer in other languages), not the button. */
    width: max-content;
    min-width: 260px;
    max-width: 480px;
    margin: 4px 0 0;
  }

  .menu-list {
    margin: 0;
    padding: 8px 6px;
    list-style: none;
  }

  .item {
    justify-content: space-between;
    gap: 16px;
  }

  .menu .sep {
    margin-top: 5px;
    padding-top: 5px;
    /* An engraved groove, as inside every plate. */
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .key {
    font-size: var(--fs-xs);
    font-weight: 400;
    color: var(--steel-1);
  }

  .item:hover:not(:disabled) .key {
    color: var(--lcd-dim);
  }

  /* One row of a fixed height: switching tools must not shift the canvas. */
  .options {
    display: flex;
    flex-wrap: nowrap;
    align-items: center;
    gap: 14px;
    height: 30px;
    overflow: hidden;
    white-space: nowrap;
  }

  .opt {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  /* Longer labels in other languages narrow the sliders before the row cuts a control off. */
  .opt input[type='range'] {
    width: 120px;
    min-width: 48px;
  }

  /* Filter dialogs: the knobs in one column, long sliders, labels and numbers aligned. */
  .knobs {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 10px;
  }

  .knobs .opt {
    display: contents;
  }

  .knobs .opt input[type='range'] {
    width: 100%;
    min-width: 280px;
  }

  .knobs .opt.check {
    display: flex;
    grid-column: 1 / -1;
  }

  /* A slider drawn on its own scale (Hue / Saturation), as in Photoshop. */
  input[type='range'].painted::-webkit-slider-runnable-track {
    height: 8px;
    background: var(--track);
  }

  input[type='range'].painted::-webkit-slider-thumb {
    margin-top: -4px;
  }

  .num {
    width: 52px;
  }

  .check {
    gap: 4px;
    /* Its words cannot shrink: the row's sliders do. */
    flex: none;
  }

  .segments {
    display: flex;
    gap: 2px;
  }

  /* Shape keys are lamps like the menu keys (2.7.13, author). */
  .segments:has(.led-key) {
    gap: 6px;
    padding: 0 3px;
  }

  .hint {
    font-size: var(--fs-sm);
  }

  .tools {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: calc(5px * var(--key-space, 1));
    padding: calc(8px * var(--key-space, 1)) 0;
    overflow: hidden;
  }

  /* Tool keys are LED keys (2.6.2, `.led-key` in global.css): the current
     tool is the lamp a little darker, sunk deeper. */
  .tool-btn {
    flex: none;
    width: 36px;
    height: 36px;
  }

  /* More tools behind this one: a small corner triangle, as in Photoshop. */
  .tool-btn.grouped::after {
    content: '';
    position: absolute;
    right: 5px;
    bottom: 5px;
    border-style: solid;
    border-width: 0 0 5px 5px;
    border-color: transparent transparent currentColor transparent;
    opacity: 0.85;
  }

  .tool-fly {
    position: fixed;
    z-index: 40;
    min-width: 210px;
  }

  .fly-plate {
    display: flex;
    flex-direction: column;
    padding: 8px 6px;
  }

  .fly-name {
    flex: 1;
  }

  .fly-key {
    font-weight: 400;
    font-size: var(--fs-xs);
    color: var(--steel-1);
  }

  .fly-item:hover .fly-key {
    color: var(--lcd-dim);
  }

  /* Primary over secondary, as in Photoshop: two colour plates in steel
     bezels overlapping by half, centred under the tool keys. The one the
     colour picker edits wears a hazard bezel. */
  .foot {
    position: absolute;
    left: 50%;
    bottom: 14px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    transform: translateX(-50%);
    pointer-events: none;
  }

  .tape {
    width: 40px;
    height: 10px;
    background: var(--tx-hazard) 0 0 / 16px 16px var(--hazard);
    box-shadow: 0 0 0 1px rgb(0 0 0 / 0.5), 1px 2px 0 rgb(0 0 0 / 0.3);
    opacity: 0.9;
  }

  /* A small vent bolted to the column: a sunken frame, a rivet in each corner. */
  .vent-box {
    display: grid;
    place-items: center;
    width: 36px;
    height: 84px;
    background:
      var(--tx-rivet) left 2px top 2px / 6px 6px no-repeat,
      var(--tx-rivet) right 2px top 2px / 6px 6px no-repeat,
      var(--tx-rivet) left 2px bottom 2px / 6px 6px no-repeat,
      var(--tx-rivet) right 2px bottom 2px / 6px 6px no-repeat,
      var(--tx-plate-3) 0 0 / 256px 256px var(--steel-2);
    box-shadow: var(--raised), 1px 2px 0 rgb(0 0 0 / 0.3);
  }

  .vent-slots {
    width: 18px;
    height: 62px;
    background: repeating-linear-gradient(var(--steel-0) 0 3px, var(--steel-4) 3px 4px, transparent 4px 7px), var(--steel-1);
    box-shadow: var(--sunken);
  }

  :global(:root[data-design='simple']) .foot {
    display: none;
  }

  .swatches {
    position: relative;
    width: 36px;
    height: 36px;
    margin-top: calc(10px * var(--key-space, 1));
    flex: none;
  }

  .swatch {
    position: absolute;
    box-sizing: border-box;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 3px solid var(--steel-3);
    background-clip: padding-box;
    box-shadow:
      inset 1px 1px 0 var(--steel-0),
      0 0 0 1px var(--steel-0);
    cursor: default;
  }

  .swatch.primary {
    left: 0;
    top: 0;
    z-index: 1;
  }

  .swatch.secondary {
    left: 12px;
    top: 12px;
  }

  .swatch[aria-pressed='true'] {
    z-index: 2;
    border-color: var(--hazard);
  }

  .viewport {
    position: relative;
    min-width: 0;
    min-height: 0;
    /* clip, not hidden: a hidden box still scrolls to a text caret typed past
       its edge, and the whole picture would slide away under the text. */
    overflow: clip;
  }

  /* The strips take 14 px (the ::-webkit-scrollbar size) on the right and at the bottom. */
  .screen {
    position: absolute;
    left: 0;
    top: 0;
    /* A canvas is a replaced element: insets do not stretch it, a size does. */
    width: calc(100% - 14px);
    height: calc(100% - 14px);
    touch-action: none;
  }

  .hscroll,
  .vscroll,
  .scroll-corner {
    position: absolute;
    z-index: 1;
  }

  .hscroll {
    left: 0;
    right: 14px;
    bottom: 0;
    height: 14px;
    overflow-x: scroll;
    overflow-y: hidden;
  }

  .vscroll {
    top: 0;
    right: 0;
    bottom: 14px;
    width: 14px;
    overflow-x: hidden;
    overflow-y: scroll;
  }

  .scroll-corner {
    right: 0;
    bottom: 0;
    width: 14px;
    height: 14px;
    background: var(--well-0);
  }

  .screen.hidden {
    visibility: hidden;
  }

  .screen.cross {
    cursor: crosshair;
  }

  .screen.ringed {
    cursor: none;
  }

  /* Brush outline: dark ring with a light one inside, readable on any picture. */
  .brush-ring {
    position: absolute;
    z-index: 2;
    box-sizing: border-box;
    border: 1px solid rgb(0 0 0 / 0.8);
    border-radius: 50%;
    box-shadow: inset 0 0 0 1px rgb(255 255 255 / 0.8);
    transform: translate(-50%, -50%);
    pointer-events: none;
  }

  .screen.zoom-out {
    cursor: zoom-out;
  }

  .screen.zoom {
    cursor: zoom-in;
  }

  .screen.panning {
    cursor: grab;
  }

  .empty {
    position: absolute;
    inset: 0;
    z-index: 1;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 12px;
    text-align: center;
  }

  .text-box {
    position: absolute;
    z-index: 5;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }

  .text-edit {
    min-width: 40px;
    min-height: 1.25em;
    padding: 0 2px;
    /* Black, not yellow (2.9.2, author). */
    border: 1px dashed var(--steel-0);
    background: transparent;
    line-height: 1.25;
    white-space: pre;
    overflow: hidden;
    resize: none;
    outline: none;
    field-sizing: content;
    transform-origin: 0 0;
  }

  .text-pop {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .text-row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 6px;
  }

  .swatch-btn {
    width: 28px;
    padding: 0;
  }

  .align-btn {
    width: 28px;
    padding: 0;
  }

  .text-color {
    width: 260px;
  }

  .sel-bar {
    position: absolute;
    z-index: 4;
  }

  .sel-row {
    display: flex;
    gap: 2px;
    padding: 2px;
  }

  .screen.dragging {
    cursor: none;
  }

  /* Up and to the right of the color picker: the color under it and its hex. */
  .pick-swatch {
    position: absolute;
    z-index: 3;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 6px;
    color: var(--text-1);
    font-size: var(--fs-xs);
    pointer-events: none;
    white-space: nowrap;
  }

  .pick-chip {
    width: 28px;
    height: 28px;
    border: 1px solid var(--border-1);
    box-shadow: inset 0 0 0 1px var(--overlay-1);
  }

  .pick-hex {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  .screen.texty {
    cursor: text;
  }

  .busy {
    position: absolute;
    left: 50%;
    top: 12px;
    z-index: 6;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 12px;
    transform: translateX(-50%);
  }

  .status {
    position: absolute;
    left: 8px;
    bottom: 20px;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    pointer-events: none;
  }

  .side {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-height: 0;
    padding: 8px;
    overflow: hidden;
  }

  .color {
    flex: none;
  }

  /* History (2.6.8, 2.7.3, author): a rusty tab as tall as the panel at the
     right edge of the canvas, an arrow in its middle; the panel slides out to
     the left with the tab on its edge, and back in. */
  .history-dock {
    position: absolute;
    top: 8px;
    right: 14px;
    z-index: 7;
    display: flex;
    height: 40%;
    min-height: 160px;
    pointer-events: none;
  }

  /* Grows to the left of the tab; the dock is pinned on the right, so the tab
     travels out with the panel (2.7.3, author). */
  .history-slide {
    width: 0;
    height: 100%;
    overflow: hidden;
    pointer-events: auto;
    transition: width var(--dur-slow) var(--ease-out);
  }

  .history-dock.open .history-slide {
    width: 224px;
  }

  /* Fixed width inside the sliding box, so rows do not rewrap while it moves. */
  .history-panel {
    display: flex;
    flex-direction: column;
    width: 220px;
    height: 100%;
    box-sizing: border-box;
    border: 2px solid var(--steel-0);
    box-shadow: var(--shadow-3);
  }

  .history-strip {
    position: relative;
    display: grid;
    place-items: center;
    align-self: stretch;
    /* A girder, not a plain plate (2.7.3, author): the vertical beam texture
       at 3 px a texel, a rivet at each end. */
    width: 15px;
    padding: 0;
    border: 0;
    background:
      var(--tx-rivet) center top 4px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) center bottom 4px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-beam-v) left top / 15px 576px repeat-y,
      var(--steel-2);
    image-rendering: pixelated;
    box-shadow:
      0 0 0 1px var(--steel-0),
      3px 4px 6px rgb(0 0 0 / 0.45);
    overflow: hidden;
    cursor: pointer;
    pointer-events: auto;
  }

  .history-strip:hover {
    filter: brightness(1.12);
  }

  /* A lit triangle: points left to pull the history out, right to put it away. */
  .strip-arrow {
    width: 0;
    height: 0;
    border-block: 5px solid transparent;
    border-inline-end: 6px solid var(--hazard);
    filter: drop-shadow(0 0 3px color-mix(in srgb, var(--hazard) 70%, transparent));
    transition: transform var(--dur-slow) var(--ease-out);
  }

  .history-dock.open .strip-arrow {
    transform: scaleX(-1);
  }

  .history-head {
    display: flex;
    flex: none;
    align-items: center;
    padding: 4px 8px;
    border-bottom: 2px solid var(--steel-0);
  }

  .history-head h3 {
    margin: 0;
  }

  .history-list {
    flex: 1;
    min-height: 0;
    margin: 0;
    border-radius: 0;
    padding: 2px;
    overflow-y: auto;
    list-style: none;
  }

  .history-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 4px 6px;
    border: 0;
    background: none;
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-sm);
    text-align: left;
    cursor: pointer;
  }

  .history-row:hover {
    background: var(--surface-3);
  }

  .history-row[aria-current='step'] {
    background: var(--surface-4);
  }

  .history-row.undone {
    color: var(--text-3);
  }

  .history-row span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .scrim {
    position: absolute;
    inset: 0;
    z-index: 40;
    background: var(--scrim-1);
  }

  .scrim.clear {
    background: none;
  }

  /* Delete color: a click on the picture round the dialog picks another colour. */
  .scrim.picker {
    cursor: crosshair;
  }

  /* Layer Style: round the dialog the left button drags the view. */
  .scrim.viewing {
    cursor: grab;
  }

  .scrim.viewing.grabbing {
    cursor: grabbing;
  }

  /* A slider with a round angle dial after its number (Wind): a fourth column. */
  /* A unit after the number takes a fourth column as well. */
  .knobs:has(.dial-row),
  .knobs:has(.opt > .muted) {
    grid-template-columns: auto 1fr auto auto;
  }

  .dial-row {
    display: contents;
  }

  .knobs .opt > .label {
    grid-column: 1;
  }

  .del-swatch {
    width: 40px;
    height: 20px;
    border: 1px solid var(--steel-0);
    box-shadow: var(--sunken);
  }

  .dialog {
    position: absolute;
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: min(340px, calc(100% - 2 * var(--beam)));
    max-width: calc(100% - 2 * var(--beam));
    max-height: calc(100% - 2 * var(--beam));
    box-sizing: border-box;
    overflow: auto;
    padding: 16px;
    box-shadow: var(--shadow-3);
  }

  /* Replace color: at the right edge (see its default position), so the
     picture it changes stays in view. */
  .replace-dialog {
    width: min(440px, calc(100% - 2 * var(--beam)));
  }

  /* The width is set: long labels take it from the sliders, not from the frame. */
  .replace-dialog .knobs .opt input[type='range'] {
    min-width: 120px;
  }

  .new-dialog {
    width: min(540px, calc(100% - 2 * var(--beam)));
  }

  /* The sheet's preview top left, its numbers to the right (3.0.5). */
  .new-top {
    display: flex;
    gap: 12px;
    align-items: stretch;
  }

  .new-preview {
    display: grid;
    flex: none;
    place-items: center;
    width: 148px;
    height: 116px;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .new-sheet {
    background-color: var(--editor-checker-light);
    box-shadow: 0 0 0 1px var(--steel-0), 2px 2px 0 rgb(0 0 0 / 0.4);
    transition:
      width var(--dur-fast) var(--ease-out),
      height var(--dur-fast) var(--ease-out);
  }

  .new-sheet.clear {
    background:
      conic-gradient(var(--editor-checker-dark) 25%, var(--editor-checker-light) 0 50%, var(--editor-checker-dark) 0 75%, var(--editor-checker-light) 0)
      0 0 / 8px 8px;
  }

  .new-fields {
    display: flex;
    flex: 1;
    flex-direction: column;
    justify-content: center;
    gap: 8px;
    min-width: 0;
  }

  .new-fields .row {
    grid-template-columns: 84px 1fr;
  }

  .new-scale {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .new-scale .label {
    min-width: 48px;
  }

  /* 340 px looked squeezed; the author asked for 60% more (2026-11-05). */
  .gradient-dialog {
    width: min(544px, calc(100% - 2 * var(--beam)));
  }

  /* Its rust is painted over the whole sheet (GRADIENT_RUST): the baked
     frame strips and the soft patches would double it. */
  .gradient-dialog.foundry-dialog::before,
  .gradient-dialog .actions::before {
    content: none;
  }

  .foundry-dialog::before {
    content: '';
    position: absolute;
    inset: var(--beam);
    z-index: 0;
    pointer-events: none;
    background: var(--tx-rust-sheet) center / 768px 768px repeat;
    mask-image: radial-gradient(ellipse at center, transparent 25%, rgb(0 0 0 / 0.15) 55%, rgb(0 0 0 / 0.65) 82%, black 100%);
    opacity: 0.65;
  }

  .foundry-dialog::after {
    content: '';
    position: absolute;
    inset: 0;
    z-index: 2;
    pointer-events: none;
    background:
      var(--tx-beam-h) left top / 384px var(--beam) repeat-x,
      var(--tx-beam-h) left bottom / 384px var(--beam) repeat-x,
      var(--tx-beam-v) left top / var(--beam) 384px repeat-y,
      var(--tx-beam-v) right top / var(--beam) 384px repeat-y;
  }

  /* Child components too (colour field, Recolor's list): the rust lay over them. */
  .foundry-dialog > :global(*) {
    position: relative;
    z-index: 1;
  }

  .style-dialog {
    width: min(860px, calc(100% - 2 * var(--beam)));
  }

  .dialog h3 {
    margin: 0 0 4px;
    cursor: move;
    user-select: none;
    touch-action: none;
  }

  .row {
    display: grid;
    grid-template-columns: 120px 1fr;
    align-items: center;
    gap: 8px;
  }

  .presets {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 6px;
    margin-bottom: 4px;
  }

  .preset {
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
    height: auto;
    padding: 5px 14px;
  }

  .preset .dims {
    font-variant-numeric: tabular-nums;
  }

  .preset .tag {
    font-size: var(--fs-2xs);
    font-weight: 400;
    opacity: 0.8;
  }

  .preset[aria-pressed='true'] {
    box-shadow: var(--pressed), inset 0 -3px 0 var(--hazard);
  }

  .actions {
    position: relative;
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }

  .foundry-dialog .actions::before {
    content: '';
    position: absolute;
    inset: calc(-1 * var(--beam));
    z-index: -1;
    pointer-events: none;
    background: var(--tx-rust-sheet) center / 768px 768px repeat;
    mask-image: radial-gradient(ellipse at center, black 0, rgb(0 0 0 / 0.45) 40%, transparent 75%);
    opacity: 0.45;
  }

  .small {
    font-size: var(--fs-sm);
  }
</style>
