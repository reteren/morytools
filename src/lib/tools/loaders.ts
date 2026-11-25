// Tool UIs are separate chunks: the app starts without parsing all of them,
// and every one is fetched in the background once the window is idle, so
// opening a tool still finds it ready (2.7.4).
import type { Component } from 'svelte'
import type { ToolId } from '../types'

type Loader = () => Promise<{ default: Component }>

const LOADERS: Partial<Record<ToolId, Loader>> = {
  'crop-stretch': () => import('../../tools/crop-stretch/CropStretchTool.svelte'),
  compress: () => import('../../tools/compress/CompressTool.svelte'),
  'texture-ripper': () => import('../../tools/texture-ripper/TextureRipperTool.svelte'),
  upscale: () => import('../../tools/upscale/UpscaleTool.svelte'),
  'remove-background': () => import('../../tools/remove-background/RemoveBackgroundTool.svelte'),
  repix: () => import('../../tools/repix/RepixTool.svelte'),
  'ico-generator': () => import('../../tools/ico-generator/IcoGeneratorTool.svelte'),
  metadata: () => import('../../tools/metadata/MetadataTool.svelte'),
  'color-picker': () => import('../../tools/color-picker/ColorPickerTool.svelte'),
  'sprite-sheet': () => import('../../tools/sprite-sheet/SpriteSheetTool.svelte'),
  converter: () => import('../../tools/converter/ConverterTool.svelte'),
  'text-styler': () => import('../../tools/text-styler/TextStylerTool.svelte'),
  'font-maker': () => import('../../tools/font-maker/FontMakerTool.svelte'),
  downloader: () => import('../../tools/downloader/DownloaderTool.svelte'),
  'pdf-editor': () => import('../../tools/pdf-editor/PdfEditorTool.svelte'),
  editor: () => import('../../tools/editor/EditorTool.svelte'),
}

const loaded = new Map<ToolId, Promise<Component>>()

/** The tool's UI, or null for a tool that has none yet (Planned). One promise per tool. */
export function toolComponent(tool: ToolId): Promise<Component> | null {
  const loader = LOADERS[tool]
  if (!loader) return null
  let p = loaded.get(tool)
  if (!p) {
    p = loader().then((m) => m.default)
    loaded.set(tool, p)
  }
  return p
}

/** Fetches every tool UI one by one while the window is idle. */
export function preloadTools(): void {
  const queue = Object.keys(LOADERS) as ToolId[]
  const idle = (fn: () => void) =>
    'requestIdleCallback' in window ? requestIdleCallback(fn, { timeout: 2000 }) : setTimeout(fn, 200)
  const next = () => {
    const tool = queue.shift()
    if (!tool) return
    void toolComponent(tool)?.then(() => idle(next), () => idle(next))
  }
  idle(next)
}
