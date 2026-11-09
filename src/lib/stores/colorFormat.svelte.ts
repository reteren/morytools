// The colour format every colour field shows (2.7.5, author: "HEX becomes a
// button that picks the format"). One choice for the whole app, kept between
// runs.
import { FORMATS, type ColorFormat } from '../color'

const KEY = 'morytools.colorFormat'

function load(): ColorFormat {
  try {
    const v = localStorage.getItem(KEY) as ColorFormat | null
    return v && FORMATS.includes(v) ? v : 'hex'
  } catch {
    return 'hex'
  }
}

export const colorFormat = $state({ value: load() })

export function setColorFormat(f: ColorFormat): void {
  colorFormat.value = f
  try {
    localStorage.setItem(KEY, f)
  } catch {
    // Storage off: the choice lasts until the app closes.
  }
}
