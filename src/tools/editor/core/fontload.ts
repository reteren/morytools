/**
 * Makes an installed font usable on the Editor's canvas even when WebView2
 * does not know it. The browser reads the system fonts once, when it starts:
 * a font installed while morytools runs shows up in the font list (Rust scans
 * the registry) but draws as the fallback serif. Such a family is loaded from
 * its file as a FontFace (asset protocol, no bytes over IPC).
 */

import * as ipc from '../../../lib/ipc'

const pending = new Map<string, Promise<boolean>>()

/** Whether the browser can draw `family`: text in it measures differently
 *  from both generic fallbacks. */
export function browserHasFont(family: string): boolean {
  const c = document.createElement('canvas').getContext('2d')
  if (!c) return true
  const probe = 'mmmmmmmmmmlli1WQ@#'
  const width = (font: string) => {
    c.font = font
    return c.measureText(probe).width
  }
  for (const generic of ['monospace', 'serif']) {
    if (width(`72px "${family}", ${generic}`) !== width(`72px ${generic}`)) return true
  }
  return false
}

/** Resolves once `family` can be drawn (true) or cannot be found (false). */
export function ensureFont(family: string): Promise<boolean> {
  const key = family.toLowerCase()
  let job = pending.get(key)
  if (!job) {
    job = load(family)
    pending.set(key, job)
    // A failed lookup may succeed later (the font gets installed).
    void job.then((ok) => {
      if (!ok) pending.delete(key)
    })
  }
  return job
}

async function load(family: string): Promise<boolean> {
  if (browserHasFont(family)) return true
  try {
    const path = await ipc.editorFontFile(family)
    if (!path) return false
    const face = new FontFace(family, `url("${ipc.fileUrl(path)}")`)
    await face.load()
    document.fonts.add(face)
    return true
  } catch {
    return false
  }
}
