/** The Font Maker project as the UI keeps it (mirror of `font_maker::Project`). */

import type { FontGlyph, FontProject } from '../../../lib/types'

export const PROJECT_VERSION = 1
export const UNITS_PER_EM = 1000

export function newProject(): FontProject {
  return {
    version: PROJECT_VERSION,
    name: 'My Font',
    mode: 'vector',
    metrics: { ascender: 800, descender: -200, capHeight: 700, xHeight: 500 },
    grid: 16,
    spacing: { left: 50, right: 50, space: 300 },
    glyphs: {},
  }
}

export function emptyGlyph(): FontGlyph {
  return { strokes: [], cells: [], left: null, right: null }
}

/** Anything read from disk, with defaults for what is missing. */
export function normalize(raw: Partial<FontProject> | null | undefined): FontProject {
  const base = newProject()
  if (!raw) return base
  const glyphs: Record<string, FontGlyph> = {}
  for (const [ch, g] of Object.entries(raw.glyphs ?? {})) {
    if ([...ch].length !== 1 || !g) continue
    glyphs[ch] = { ...emptyGlyph(), ...g, strokes: (g.strokes ?? []).map((s) => ({ ...s, points: s.points ?? [], outline: s.outline ?? [], erase: !!s.erase })) }
  }
  return {
    ...base,
    ...raw,
    metrics: { ...base.metrics, ...raw.metrics },
    spacing: { ...base.spacing, ...raw.spacing },
    glyphs,
  }
}

/** Whether the glyph has ink for the project's mode. */
export function isDrawn(project: FontProject, glyph: FontGlyph | undefined): boolean {
  if (!glyph) return false
  return project.mode === 'pixel'
    ? glyph.cells.length > 0
    : glyph.strokes.some((s) => !s.erase && (s.points.length > 0 || s.outline.length >= 3))
}
