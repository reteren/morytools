// The mouse wheel moves any range slider the pointer is over (author,
// 2026-11-06: "all sliders should follow the wheel when I hover them").
// One notch is one step (about 1/200 of a long scale), Shift makes it ten. The slider gets the same
// `input` event a drag sends, then `change` once the wheel goes quiet, so
// every slider in the app reacts without its own handler.

const SETTLE_MS = 250

export function installRangeWheel(): () => void {
  const pending = new Map<HTMLInputElement, number>()

  const onWheel = (e: WheelEvent): void => {
    const el = e.target
    if (!(el instanceof HTMLInputElement) || el.type !== 'range' || el.disabled) return
    if (e.deltaY === 0 && e.deltaX === 0) return
    e.preventDefault()
    const min = el.min === '' ? 0 : Number(el.min)
    const max = el.max === '' ? 100 : Number(el.max)
    const step = el.step === 'any' ? (max - min) / 100 : el.step === '' ? 1 : Number(el.step)
    // Long scales (1-1000 px) would need hundreds of notches: a notch is then
    // a whole number of steps, about 1/200 of the scale.
    const notch = step * Math.max(1, Math.round((max - min) / step / 200))
    // Shift+wheel arrives as horizontal scroll in WebView2.
    const dir = -Math.sign(e.deltaY !== 0 ? e.deltaY : e.deltaX)
    const before = el.value
    const next = Math.min(max, Math.max(min, Number(el.value) + dir * notch * (e.shiftKey ? 10 : 1)))
    // Snap to the step grid the way the browser does for drags.
    const snapped = Math.round((next - min) / step) * step + min
    el.value = String(Number(snapped.toFixed(6)))
    if (el.value === before) return
    el.dispatchEvent(new Event('input', { bubbles: true }))
    window.clearTimeout(pending.get(el))
    pending.set(el, window.setTimeout(() => {
      pending.delete(el)
      el.dispatchEvent(new Event('change', { bubbles: true }))
    }, SETTLE_MS))
  }

  // Not passive: the page must not scroll while a slider takes the wheel.
  window.addEventListener('wheel', onWheel, { passive: false, capture: true })
  return () => window.removeEventListener('wheel', onWheel, { capture: true })
}
