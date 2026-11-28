<!--
  An always-open color picker in the Foundry style: a saturation/brightness
  square and a hue strip sunk into wells, and a colour code field. The key in
  front of the field picks the format (HEX, RGB, HSL, HSV, OKLCH, CMYK; one
  choice for the whole app, 2.7.5); the field takes a colour typed or pasted
  in any of them. Works in HSV inside so the hue does not jump when the color
  goes grey; `color` is plain RGB.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { channelsOf, CHANNELS, format, FORMATS, fromChannels, hex, parseColor, type ColorFormat } from '../color'
  import { colorFormat, setColorFormat } from '../stores/colorFormat.svelte'
  import Dropdown from './Dropdown.svelte'

  type Rgb = [number, number, number]

  let {
    color = $bindable(),
    squareHeight = 132,
  }: {
    color: Rgb
    /** Height of the saturation/brightness square, px. */
    squareHeight?: number
  } = $props()

  const formatOptions = $derived(FORMATS.map((f) => ({ value: f, label: t(`color.format.${f}`) })))

  let h = $state(0)
  let s = $state(0)
  let v = $state(0)
  let hexText = $state('')
  /** The RGB this component last produced, to tell outside changes apart. */
  let own: Rgb | null = null

  function toText([r, g, b]: Rgb): string {
    const text = format({ r, g, b }, colorFormat.value)
    return colorFormat.value === 'hex' ? text.toUpperCase() : text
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
  // The code follows the colour and the chosen format.
  $effect(() => {
    hexText = toText(color)
  })

  $effect(() => {
    const c = color
    if (own && own[0] === c[0] && own[1] === c[1] && own[2] === c[2]) return
    const [nh, ns, nv] = rgbToHsv(c)
    if (ns > 0 && nv > 0) h = nh
    if (nv > 0) s = ns
    v = nv
    own = null
  })

  // Channel sliders under the field (2.7.8, author): the numbers the chosen
  // format is made of. HEX and HSV drive the square's own h / s / v, so the
  // hue survives grey; the others keep the values being dragged, so a channel
  // that a colour cannot show (the hue of a grey in HSL) is not lost mid-drag.
  const hsvLike = $derived(colorFormat.value === 'hex' || colorFormat.value === 'hsv')
  const channels = $derived(CHANNELS[colorFormat.value])
  let held = $state<number[]>([])
  let heldFor: Rgb | null = null
  let heldFormat = ''

  $effect(() => {
    const c = color
    const f = colorFormat.value
    if (f === 'hex' || f === 'hsv') return
    if (heldFor && heldFormat === f && heldFor[0] === c[0] && heldFor[1] === c[1] && heldFor[2] === c[2]) return
    held = channelsOf({ r: c[0], g: c[1], b: c[2] }, f)
    heldFor = null
  })

  const values = $derived(hsvLike ? [h, s * 100, v * 100] : held)

  function setChannel(i: number, x: number): void {
    if (!Number.isFinite(x)) return
    const ch = channels[i]!
    x = Math.max(ch.min, Math.min(ch.max, x))
    if (hsvLike) {
      if (i === 0) h = Math.min(359.9, x)
      else if (i === 1) s = x / 100
      else v = x / 100
      commit()
      return
    }
    const next = [...held]
    next[i] = x
    held = next
    const c = fromChannels(colorFormat.value, next)
    const rgb: Rgb = [c.r, c.g, c.b]
    heldFor = rgb
    heldFormat = colorFormat.value
    color = rgb
  }

  /** The other channels as a track draws them: a dark or grey colour must
   *  not paint every track black (2.7.9, author: "why are the sliders
   *  black?"). Hue runs a full rainbow, saturation and chroma at full light,
   *  C/M/Y without black ink; the lightness tracks keep the real colour. */
  function trackBase(f: ColorFormat, i: number): number[] {
    const v = [...values]
    if (f === 'hsv') {
      if (i === 0) return [v[0]!, 100, 100]
      if (i === 1) v[2] = 100
    } else if (f === 'hsl') {
      if (i === 0) return [v[0]!, 100, 50]
      if (i === 1) v[2] = 50
    } else if (f === 'oklch') {
      if (i === 2) return [70, 0.15, v[2]!]
      if (i === 1) v[0] = 70
    } else if (f === 'cmyk' && i < 3) v[3] = 0
    return v
  }

  /** The colour along one channel, the others held: the slider's track. */
  function track(i: number): string {
    const ch = channels[i]!
    const f = hsvLike ? 'hsv' : colorFormat.value
    const base = trackBase(f, i)
    const stops = Array.from({ length: 13 }, (_, k) => {
      const vals = [...base]
      vals[i] = ch.min + ((ch.max - ch.min) * k) / 12
      return hex(fromChannels(f, vals))
    })
    return `linear-gradient(to right, ${stops.join(', ')})`
  }

  const shown = (x: number | undefined, step: number) => (x === undefined ? '' : step < 1 ? x.toFixed(3) : String(Math.round(x)))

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
    const c = parseColor(hexText, colorFormat.value)
    if (!c) {
      hexText = toText(color)
      return
    }
    color = [c.r, c.g, c.b]
    // The same colour typed another way: show it back in this field's format.
    hexText = toText(color)
  }
</script>

<div class="color-field">
  <div
    class="square well"
    style:height="{squareHeight}px"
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
    <span class="format" title={t('color.formatTip')}>
      <Dropdown value={colorFormat.value} options={formatOptions} label={t('color.formatTip')} onChange={setColorFormat} />
    </span>
    <input
      class="field"
      class:upper={colorFormat.value === 'hex'}
      spellcheck="false"
      aria-label={t('color.formatTip')}
      bind:value={hexText}
      onchange={onHex}
      onkeydown={(e) => {
        if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur()
      }}
    />
  </label>
  <div class="channels">
    {#each channels as ch, i (colorFormat.value + ch.key + i)}
      <label class="channel">
        <span class="key">{ch.key}</span>
        <input
          type="range"
          min={ch.min}
          max={ch.max}
          step={ch.step}
          value={values[i] ?? 0}
          style:--track={track(i)}
          aria-label={`${t(`color.format.${colorFormat.value}`)} ${ch.key}`}
          oninput={(e) => setChannel(i, Number(e.currentTarget.value))}
        />
        <input
          class="field num"
          type="number"
          min={ch.min}
          max={ch.max}
          step={ch.step}
          value={shown(values[i], ch.step)}
          aria-label={`${t(`color.format.${colorFormat.value}`)} ${ch.key}`}
          onchange={(e) => setChannel(i, Number(e.currentTarget.value))}
          onkeydown={(e) => {
            if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur()
          }}
        />
      </label>
    {/each}
  </div>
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
  }

  .hex .field.upper {
    text-transform: uppercase;
  }

  .format {
    display: contents;
  }

  .channels {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .channel {
    display: grid !important;
    grid-template-columns: 14px minmax(0, 1fr) 58px;
    align-items: center;
    gap: 6px;
  }

  .key {
    font-size: var(--fs-sm);
    font-weight: 700;
    text-align: center;
  }

  .channel input[type='range'] {
    width: 100%;
    min-width: 0;
  }

  /* The track shows the colour the channel runs through. */
  .channel input[type='range']::-webkit-slider-runnable-track {
    height: 8px;
    background: var(--track);
    box-shadow: var(--sunken);
  }

  .channel input[type='range']::-webkit-slider-thumb {
    margin-top: -4px;
  }

  .num {
    width: 100%;
    min-width: 0;
    font-variant-numeric: tabular-nums;
  }
</style>
