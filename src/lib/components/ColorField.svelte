<!--
  An always-open color picker in the Foundry style: a saturation/brightness
  square and a hue strip sunk into wells, and a HEX field. Works in HSV inside
  so the hue does not jump when the color goes grey; `color` is plain RGB.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'

  type Rgb = [number, number, number]

  let { color = $bindable() }: { color: Rgb } = $props()

  let h = $state(0)
  let s = $state(0)
  let v = $state(0)
  let hexText = $state('')
  /** The RGB this component last produced, to tell outside changes apart. */
  let own: Rgb | null = null

  function toHex([r, g, b]: Rgb): string {
    return '#' + [r, g, b].map((n) => n.toString(16).padStart(2, '0')).join('').toUpperCase()
  }

  function hsvToRgb(hh: number, ss: number, vv: number): Rgb {
    const f = (n: number) => {
      const k = (n + hh / 60) % 6
      return Math.round((vv - vv * ss * Math.max(0, Math.min(k, 4 - k, 1))) * 255)
    }
    return [f(5), f(3), f(1)]
  }

  function rgbToHsv([r, g, b]: Rgb): [number, number, number] {
    const [rr, gg, bb] = [r / 255, g / 255, b / 255]
    const max = Math.max(rr, gg, bb)
    const d = max - Math.min(rr, gg, bb)
    let hh = 0
    if (d > 0) {
      if (max === rr) hh = 60 * (((gg - bb) / d) % 6)
      else if (max === gg) hh = 60 * ((bb - rr) / d + 2)
      else hh = 60 * ((rr - gg) / d + 4)
    }
    return [(hh + 360) % 360, max === 0 ? 0 : d / max, max]
  }

  // A color set from outside (a swatch, the eyedropper) moves the handles;
  // grey keeps the hue the user had.
  $effect(() => {
    const c = color
    hexText = toHex(c)
    if (own && own[0] === c[0] && own[1] === c[1] && own[2] === c[2]) return
    const [nh, ns, nv] = rgbToHsv(c)
    if (ns > 0 && nv > 0) h = nh
    if (nv > 0) s = ns
    v = nv
    own = null
  })

  function commit(): void {
    const c = hsvToRgb(h, s, v)
    own = c
    color = c
  }

  function drag(e: PointerEvent, apply: (fx: number, fy: number) => void): void {
    if (e.button !== 0) return
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const move = (ev: PointerEvent) => {
      const r = el.getBoundingClientRect()
      apply(Math.max(0, Math.min(1, (ev.clientX - r.left) / r.width)), Math.max(0, Math.min(1, (ev.clientY - r.top) / r.height)))
      commit()
    }
    const up = () => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
    move(e)
  }

  function onSquareKey(e: KeyboardEvent): void {
    const step = e.shiftKey ? 0.1 : 0.01
    const moves: Record<string, () => void> = {
      ArrowLeft: () => (s = Math.max(0, s - step)),
      ArrowRight: () => (s = Math.min(1, s + step)),
      ArrowUp: () => (v = Math.min(1, v + step)),
      ArrowDown: () => (v = Math.max(0, v - step)),
    }
    moves[e.key]?.()
    if (moves[e.key]) {
      commit()
      e.preventDefault()
    }
  }

  function onHueKey(e: KeyboardEvent): void {
    const step = e.shiftKey ? 10 : 1
    if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') h = (h - step + 360) % 360
    else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') h = (h + step) % 360
    else return
    commit()
    e.preventDefault()
  }

  function onHex(): void {
    const m = /^#?([0-9a-f]{6}|[0-9a-f]{3})$/i.exec(hexText.trim())
    if (!m) {
      hexText = toHex(color)
      return
    }
    let hex = m[1]!
    if (hex.length === 3) hex = [...hex].map((c) => c + c).join('')
    const n = parseInt(hex, 16)
    color = [(n >> 16) & 255, (n >> 8) & 255, n & 255]
  }
</script>

<div class="color-field">
  <div
    class="square well"
    role="slider"
    tabindex="0"
    aria-label={t('color.square')}
    aria-valuenow={Math.round(s * 100)}
    style:--hue="hsl({h} 100% 50%)"
    onpointerdown={(e) => drag(e, (fx, fy) => ((s = fx), (v = 1 - fy)))}
    onkeydown={onSquareKey}
  >
    <span class="knob" style:left="{s * 100}%" style:top="{(1 - v) * 100}%"></span>
  </div>
  <div
    class="hue well"
    role="slider"
    tabindex="0"
    aria-label={t('color.hue')}
    aria-valuemin="0"
    aria-valuemax="360"
    aria-valuenow={Math.round(h)}
    onpointerdown={(e) => drag(e, (fx) => (h = Math.min(359.9, fx * 360)))}
    onkeydown={onHueKey}
    onwheel={(e) => {
      e.preventDefault()
      h = (h - Math.sign(e.deltaY || e.deltaX) * (e.shiftKey ? 10 : 1) + 360) % 360
      commit()
    }}
  >
    <span class="slider" style:left="{(h / 360) * 100}%"></span>
  </div>
  <label class="hex">
    <span class="label">{t('color.hex')}</span>
    <input
      class="field"
      spellcheck="false"
      maxlength="7"
      bind:value={hexText}
      onchange={onHex}
      onkeydown={(e) => {
        if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur()
      }}
    />
  </label>
</div>

<style>
  .color-field {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .square,
  .hue {
    position: relative;
    padding: 0;
    touch-action: none;
    cursor: crosshair;
    outline: none;
  }

  .square:focus-visible,
  .hue:focus-visible {
    outline: 1px dotted var(--hazard);
    outline-offset: 2px;
  }

  /* The well's bevel frames the gradient; the gradient sits 2 px in. */
  .square {
    height: 132px;
    background:
      linear-gradient(to top, #000, transparent) content-box,
      linear-gradient(to right, #fff, var(--hue)) content-box,
      var(--well-0);
    padding: 2px;
  }

  .hue {
    height: 16px;
    padding: 2px;
    background:
      linear-gradient(to right, #f00, #ff0 16.66%, #0f0 33.33%, #0ff 50%, #00f 66.66%, #f0f 83.33%, #f00) content-box,
      var(--well-0);
    cursor: ew-resize;
  }

  /* A small steel ring: dark and light edges so it reads on any color. */
  .knob {
    position: absolute;
    width: 10px;
    height: 10px;
    margin: -5px 0 0 -5px;
    box-shadow:
      0 0 0 1px var(--well-0),
      inset 0 0 0 1px var(--lcd-text),
      inset 0 0 0 2px var(--well-0);
    pointer-events: none;
  }

  /* A steel slider riding the strip, like the scrollbar thumb. */
  .slider {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 6px;
    margin-left: -3px;
    background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3);
    box-shadow: var(--raised-soft), 0 0 0 1px var(--steel-0);
    pointer-events: none;
  }

  .hex {
    display: flex;
    flex-direction: row !important;
    align-items: center;
    gap: 8px;
  }

  .hex .field {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono, monospace);
    text-transform: uppercase;
  }
</style>
