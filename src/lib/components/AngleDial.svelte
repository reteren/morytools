<script lang="ts">
  // A round dial for an angle (the Wind filter, author 2026-11-08), drawn
  // like the gradient window's: the needle points where the angle goes,
  // 0° right, 90° down. Drag on it, roll the wheel (Shift: 10°) or use arrows.
  let {
    value,
    label,
    onChange,
    onSettle,
  }: {
    /** Degrees, 0..359. */
    value: number
    label: string
    onChange: (deg: number) => void
    /** After a drag, a wheel step or a key: one undo step for the dialog. */
    onSettle?: () => void
  } = $props()

  const wrap = (v: number): number => ((Math.round(v) % 360) + 360) % 360

  function at(e: PointerEvent, dial: HTMLElement): void {
    const box = dial.getBoundingClientRect()
    const a = (Math.atan2(e.clientY - box.top - box.height / 2, e.clientX - box.left - box.width / 2) * 180) / Math.PI
    onChange(wrap(a))
  }

  function drag(e: PointerEvent): void {
    if (e.button !== 0) return
    const dial = e.currentTarget as HTMLElement
    dial.setPointerCapture(e.pointerId)
    const move = (ev: PointerEvent): void => at(ev, dial)
    const end = (): void => {
      dial.removeEventListener('pointermove', move)
      dial.removeEventListener('pointerup', end)
      dial.removeEventListener('pointercancel', end)
      onSettle?.()
    }
    dial.addEventListener('pointermove', move)
    dial.addEventListener('pointerup', end)
    dial.addEventListener('pointercancel', end)
    at(e, dial)
  }
</script>

<div
  class="dial well"
  role="slider"
  tabindex="0"
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="359"
  aria-valuenow={wrap(value)}
  onpointerdown={drag}
  onkeydown={(e) => {
    if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') onChange(wrap(value - (e.shiftKey ? 10 : 1)))
    else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') onChange(wrap(value + (e.shiftKey ? 10 : 1)))
    else return
    e.preventDefault()
    e.stopPropagation()
    onSettle?.()
  }}
  onwheel={(e) => {
    e.preventDefault()
    onChange(wrap(value - Math.sign(e.deltaY || e.deltaX) * (e.shiftKey ? 10 : 1)))
    onSettle?.()
  }}
>
  <span class="needle" style:transform="rotate({value}deg)"></span>
</div>

<style>
  .dial {
    position: relative;
    flex: none;
    width: calc(var(--group-header-h) * 1.6);
    height: calc(var(--group-header-h) * 1.6);
    border-radius: var(--r-pill);
    cursor: crosshair;
    touch-action: none;
  }
  .needle {
    position: absolute;
    inset: 50% auto auto 50%;
    width: calc(var(--group-header-h) * 0.65);
    height: var(--bevel);
    transform-origin: left center;
    background: var(--hazard);
    pointer-events: none;
  }
</style>
