export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`
}

/** "−73%" / "+5%" relative to the original size. */
export function formatDelta(before: number, after: number): string {
  if (before <= 0) return ''
  const pct = Math.round(((after - before) / before) * 100)
  return pct <= 0 ? `−${Math.abs(pct)}%` : `+${pct}%`
}

/** File name of a Windows or POSIX path. */
export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path
}

/** Folder of a path, for "Show in folder" and Save As defaults. */
export function dirName(path: string): string {
  const i = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))
  return i > 0 ? path.slice(0, i) : path
}
