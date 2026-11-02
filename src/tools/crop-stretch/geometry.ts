// Crop frame geometry, in source-image pixels. Pure functions so the
// Photoshop-style handle behaviour (docs/tools/crop-stretch.md) stays out of
// the component.

import type { CropRect } from '../../lib/types'

export type Handle = 'n' | 's' | 'e' | 'w' | 'ne' | 'nw' | 'se' | 'sw'
export const HANDLES: Handle[] = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w']

export interface Size {
  width: number
  height: number
}

export type RatioPreset = '1:1' | '4:3' | '3:2' | '16:9' | '9:16' | 'original'
/** One-shot frame shapes: picking one sets the frame, dragging stays free (Shift keeps proportions). */
export const RATIO_PRESETS: RatioPreset[] = ['1:1', '4:3', '3:2', '16:9', '9:16', 'original']

/** Width / height for a preset. */
export function ratioOf(preset: RatioPreset, image: Size): number {
  switch (preset) {
    case 'original':
      return image.width / image.height
    default: {
      const [w, h] = preset.split(':').map(Number) as [number, number]
      return w / h
    }
  }
}

export function fullRect(image: Size): CropRect {
  return { x: 0, y: 0, width: image.width, height: image.height }
}

export function isFull(rect: CropRect, image: Size): boolean {
  return rect.x === 0 && rect.y === 0 && rect.width === image.width && rect.height === image.height
}

export function sameRect(a: CropRect, b: CropRect): boolean {
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height
}

/** Integer rectangle, at least 1×1, fully inside the image. */
export function clampRect(rect: CropRect, image: Size): CropRect {
  const width = Math.max(1, Math.min(image.width, Math.round(rect.width)))
  const height = Math.max(1, Math.min(image.height, Math.round(rect.height)))
  const x = Math.max(0, Math.min(image.width - width, Math.round(rect.x)))
  const y = Math.max(0, Math.min(image.height - height, Math.round(rect.y)))
  return { x, y, width, height }
}

export function moveRect(rect: CropRect, dx: number, dy: number, image: Size): CropRect {
  return clampRect({ ...rect, x: rect.x + dx, y: rect.y + dy }, image)
}

/** Largest rectangle with `ratio` that fits inside `rect`, centred on it. */
export function fitRatio(rect: CropRect, ratio: number | null, image: Size): CropRect {
  if (ratio === null) return rect
  let width = rect.width
  let height = width / ratio
  if (height > rect.height) {
    height = rect.height
    width = height * ratio
  }
  return clampRect(
    { x: rect.x + (rect.width - width) / 2, y: rect.y + (rect.height - height) / 2, width, height },
    image,
  )
}

// One axis of a drag: where the fixed side is and which way the frame grows.
// dir 1 = grows to +, -1 = grows to -, 0 = symmetric around the anchor (Alt).
interface Axis {
  anchor: number
  dir: 1 | -1 | 0
  length: number
}

function axisFor(lo: number, hi: number, moveLo: boolean, moveHi: boolean, delta: number, fromCenter: boolean): Axis {
  const center = (lo + hi) / 2
  if (!moveLo && !moveHi) return { anchor: center, dir: 0, length: hi - lo }
  if (fromCenter) {
    const half = (hi - lo) / 2 + (moveHi ? delta : -delta)
    return { anchor: center, dir: 0, length: Math.abs(half) * 2 }
  }
  const anchor = moveHi ? lo : hi
  const edge = (moveHi ? hi : lo) + delta
  const raw = edge - anchor
  return { anchor, dir: raw >= 0 ? 1 : -1, length: Math.abs(raw) }
}

function room(axis: Axis, size: number): number {
  if (axis.dir === 1) return size - axis.anchor
  if (axis.dir === -1) return axis.anchor
  return 2 * Math.min(axis.anchor, size - axis.anchor)
}

function start(axis: Axis, length: number): number {
  if (axis.dir === 1) return axis.anchor
  if (axis.dir === -1) return axis.anchor - length
  return axis.anchor - length / 2
}

/**
 * Drags `handle` of `from` by (dx, dy). `ratio` keeps width/height (a preset
 * or Shift); `fromCenter` scales around the centre (Alt).
 */
export function dragHandle(
  from: CropRect,
  handle: Handle,
  dx: number,
  dy: number,
  image: Size,
  ratio: number | null,
  fromCenter: boolean,
): CropRect {
  const x = axisFor(from.x, from.x + from.width, handle.includes('w'), handle.includes('e'), dx, fromCenter)
  const y = axisFor(from.y, from.y + from.height, handle.includes('n'), handle.includes('s'), dy, fromCenter)
  let width = x.length
  let height = y.length
  if (ratio !== null) {
    const corner = handle.length === 2
    if (handle === 'e' || handle === 'w' || (corner && width / ratio >= height)) height = width / ratio
    else width = height * ratio
  }
  width = Math.max(1, width)
  height = Math.max(1, height)
  const fit = Math.min(1, room(x, image.width) / width, room(y, image.height) / height)
  if (ratio !== null) {
    width *= fit
    height *= fit
  } else {
    width = Math.min(width, room(x, image.width))
    height = Math.min(height, room(y, image.height))
  }
  return clampRect({ x: start(x, width), y: start(y, height), width, height }, image)
}

/** A new frame drawn from `origin` to `point` (drag outside the current frame). */
export function drawRect(
  origin: { x: number; y: number },
  point: { x: number; y: number },
  image: Size,
  ratio: number | null,
  fromCenter: boolean,
): CropRect {
  const seed = { x: origin.x, y: origin.y, width: 0, height: 0 }
  return dragHandle(seed, 'se', point.x - origin.x, point.y - origin.y, image, ratio, fromCenter)
}
