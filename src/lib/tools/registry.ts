// Frontend side of the tool list. Ids, statuses and phases come from Rust
// (`list_tools`, crates/mory-tools/src/lib.rs); what lives here is only what
// the UI needs on top: which file kinds a tool accepts (mirror of
// `ToolId::accepts` in crates/mory-core/src/tool.rs) and its icon.

import type { MediaKind, ToolId } from '../types'

export interface ToolMeta {
  accepts: MediaKind[]
  /** SVG path data, 24×24 viewBox, stroked. Placeholder art until the design pass. */
  icon: string
}

export const TOOL_META: Record<ToolId, ToolMeta> = {
  compress: {
    accepts: ['image', 'animated', 'video', 'audio'],
    icon: 'M4 14h6v6M20 10h-6V4M14 10l7-7M3 21l7-7',
  },
  'crop-stretch': {
    accepts: ['image', 'animated', 'video', 'audio'],
    icon: 'M6 2v14a2 2 0 0 0 2 2h14M18 22V8a2 2 0 0 0-2-2H2',
  },
  converter: {
    accepts: ['image', 'animated', 'video', 'audio', 'vector', 'pdf', 'document', 'ebook'],
    icon: 'M4 7h14l-3-3M20 17H6l3 3',
  },
  upscale: {
    accepts: ['image'],
    icon: 'M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9zM19 16v5M16.5 18.5h5',
  },
  'texture-ripper': {
    accepts: ['image'],
    icon: 'M4 6l14-2 2 14-16 2zM9 9.5l6-.5.5 6-6 .5z',
  },
  'remove-background': {
    accepts: ['image'],
    icon: 'M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 21a8 8 0 0 1 16 0',
  },
  'ico-generator': {
    accepts: ['image', 'vector'],
    icon: 'M3 3h8v8H3zM14 3h7v7h-7zM14 14h4v4h-4zM3 14h5v5H3z',
  },
  metadata: {
    accepts: ['image', 'animated', 'video', 'audio', 'pdf'],
    icon: 'M20.6 13.4l-7.2 7.2a2 2 0 0 1-2.8 0L3 13V3h10l7.6 7.6a2 2 0 0 1 0 2.8zM7.5 7.5h.01',
  },
  'color-picker': {
    accepts: ['image', 'animated'],
    icon: 'M2 22l1-4L14 7l3 3L6 21zM14 7l3-3a2.1 2.1 0 0 1 3 3l-3 3',
  },
  'sprite-sheet': {
    accepts: ['image', 'animated', 'video'],
    icon: 'M3 3h18v18H3zM3 9h18M3 15h18M9 3v18M15 3v18',
  },
  'pdf-editor': {
    accepts: ['pdf', 'image', 'animated'],
    icon: 'M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6M8 13h8M8 17h5',
  },
  editor: {
    accepts: ['image'],
    icon: 'M4 20l4-1 11-11-3-3L5 16zM14 6l3 3',
  },
  repix: {
    accepts: ['image'],
    icon: 'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h3v3h-3zM17 17h3v3h-3z',
  },
  // Typed text; pictures for the ASCII tab.
  'text-styler': {
    accepts: ['image', 'animated'],
    icon: 'M4 7V5h12v2M10 5v14M7 19h6M15 13l2-2 2 2M17 11v8',
  },
  // Drawn in the tool, no files.
  'font-maker': {
    accepts: [],
    icon: 'M4 20L10 4h1l6 16M6.5 14h8M17 4c1.5 2 2.5 4 3 7',
  },
  // Pasted links, no files.
  downloader: {
    accepts: [],
    icon: 'M12 3v12M7 10l5 5 5-5M4 16v5h16v-5',
  },
}

/** Grid order: the iloveimg-style essentials first, then the rest. */
export const TOOL_ORDER: ToolId[] = [
  'compress',
  'crop-stretch',
  'converter',
  'upscale',
  'remove-background',
  'repix',
  'texture-ripper',
  'ico-generator',
  'metadata',
  'color-picker',
  'sprite-sheet',
  'text-styler',
  'font-maker',
  'pdf-editor',
  'editor',
  'downloader',
]

export function accepts(tool: ToolId, kind: MediaKind): boolean {
  return TOOL_META[tool].accepts.includes(kind)
}
