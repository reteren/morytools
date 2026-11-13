<!--
  Sparks off the scrollbar slider (2.2.9, author: like the saw's sparks during
  an upscale, when the slider moves sparks fly off it, at its top or its
  bottom depending on which way it goes). One canvas over the whole window;
  any scroll of any box with a visible scrollbar throws sparks from the
  slider's trailing end, the one the iron is dragged away from, in proportion
  to how far it moved. The same pixel squares as SawSpinner: white-hot to
  orange to gone, under gravity, on the 2 px grid. Off with reduced motion.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { isSimple } from '../design.svelte'

  const BAR = 14 // ::-webkit-scrollbar width / height (global.css)
  const MIN_THUMB = 28

  type Spark = { x: number; y: number; vx: number; vy: number; life: number; max: number }

  let canvas: HTMLCanvasElement | undefined = $state()

  onMount(() => {
    const cv = canvas
    const ctx = cv?.getContext('2d')
    if (!cv || !ctx) return
    const css = getComputedStyle(document.documentElement)
    const core = css.getPropertyValue('--spark-core').trim() || '#fff3c4'
    const spark = css.getPropertyValue('--spark').trim() || '#ffc35c'
    const hot = css.getPropertyValue('--hot').trim() || '#ff7a1a'

    const sparks: Spark[] = []
    const lastTop = new WeakMap<Element, number>()
    const lastLeft = new WeakMap<Element, number>()
    const lastRangeValue = new WeakMap<HTMLInputElement, number>()
    let raf = 0
    let last = 0

    const resize = () => {
      cv.width = window.innerWidth
      cv.height = window.innerHeight
    }
    resize()

    const reduced = () =>
      isSimple() ||
      document.documentElement.classList.contains('reduced-motion') ||
      window.matchMedia('(prefers-reduced-motion: reduce)').matches

    /** Throw `n` sparks from (x, y) backwards along (dx, dy), fanned out
     *  into the page: left of a vertical slider, above a horizontal one. */
    const emit = (x: number, y: number, dx: number, dy: number, n: number) => {
      for (let i = 0; i < n; i++) {
        const v = 60 + Math.random() * 170
        const along = 0.4 + Math.random() * 0.8
        const out = 0.25 + Math.random() * 0.9
        const max = 0.22 + Math.random() * 0.4
        sparks.push({
          x: x + (dy !== 0 ? (Math.random() - 0.5) * 6 : 0),
          y: y + (dx !== 0 ? (Math.random() - 0.5) * 6 : 0),
          vx: (dy !== 0 ? -out : dx * along) * v,
          vy: (dy !== 0 ? dy * along : -out) * v,
          life: max,
          max,
        })
      }
      if (!raf) {
        last = performance.now()
        raf = requestAnimationFrame(frame)
      }
    }

    const frame = (now: number) => {
      const dt = Math.min(0.05, (now - last) / 1000)
      last = now
      ctx.clearRect(0, 0, cv.width, cv.height)
      for (let i = sparks.length - 1; i >= 0; i--) {
        const s = sparks[i]!
        s.life -= dt
        if (s.life <= 0) {
          sparks.splice(i, 1)
          continue
        }
        s.vy += 420 * dt
        s.vx *= 0.985
        s.x += s.vx * dt
        s.y += s.vy * dt
        const k = s.life / s.max
        ctx.fillStyle = k > 0.7 ? core : k > 0.35 ? spark : hot
        ctx.globalAlpha = Math.min(1, k * 1.6)
        const px = k > 0.6 ? 2 : 1
        ctx.fillRect(Math.round(s.x / 2) * 2, Math.round(s.y / 2) * 2, px, px)
      }
      ctx.globalAlpha = 1
      raf = sparks.length ? requestAnimationFrame(frame) : 0
    }

    const onScroll = (event: Event) => {
      const el = event.target
      if (!(el instanceof Element)) return
      const top = el.scrollTop
      const left = el.scrollLeft
      const dTop = top - (lastTop.get(el) ?? top)
      const dLeft = left - (lastLeft.get(el) ?? left)
      lastTop.set(el, top)
      lastLeft.set(el, left)
      if (reduced()) return
      const box = el.getBoundingClientRect()
      const style = getComputedStyle(el)
      const density = Math.max(0, Math.min(1, Number(el.getAttribute('data-spark-density') ?? 1)))
      const borderL = parseFloat(style.borderLeftWidth) || 0
      const borderT = parseFloat(style.borderTopWidth) || 0
      // Vertical slider: only when the box shows a vertical scrollbar.
      if (dTop !== 0 && el.scrollHeight > el.clientHeight && (el as HTMLElement).offsetWidth - el.clientWidth - borderL * 2 >= BAR - 1) {
        const track = el.clientHeight
        const thumb = Math.max(MIN_THUMB, (track * track) / el.scrollHeight)
        const at = (top / (el.scrollHeight - track)) * (track - thumb)
        const x = box.left + borderL + el.clientWidth + BAR / 2
        const down = dTop > 0
        // Moving down, the iron drags away from its top end: sparks fly up off it.
        const y = box.top + borderT + (down ? at : at + thumb)
        emit(x, y, 0, down ? -1 : 1, Math.round(Math.min(18, 4 + Math.round(Math.abs(dTop) / 10)) * density))
      }
      if (dLeft !== 0 && el.scrollWidth > el.clientWidth && (el as HTMLElement).offsetHeight - el.clientHeight - borderT * 2 >= BAR - 1) {
        const track = el.clientWidth
        const thumb = Math.max(MIN_THUMB, (track * track) / el.scrollWidth)
        const at = (left / (el.scrollWidth - track)) * (track - thumb)
        const y = box.top + borderT + el.clientHeight + BAR / 2
        const right = dLeft > 0
        const x = box.left + borderL + (right ? at : at + thumb)
        emit(x, y, right ? -1 : 1, 0, Math.round(Math.min(18, 4 + Math.round(Math.abs(dLeft) / 10)) * density))
      }
    }

    const rememberRangeValue = (event: Event) => {
      const input = event.target
      if (input instanceof HTMLInputElement && input.type === 'range') lastRangeValue.set(input, input.valueAsNumber)
    }

    const onRangeInput = (event: Event) => {
      const input = event.target
      if (!(input instanceof HTMLInputElement) || input.type !== 'range') return
      const value = input.valueAsNumber
      const previous = lastRangeValue.get(input) ?? Number(input.defaultValue)
      lastRangeValue.set(input, value)
      const min = Number(input.min || 0)
      const max = Number(input.max || 100)
      if (reduced() || !Number.isFinite(previous) || !Number.isFinite(value) || max <= min || value === previous) return
      const box = input.getBoundingClientRect()
      if (box.width <= 0 || box.height <= 0) return
      const thumbWidth = Math.min(box.width, Math.max(12, Math.min(20, box.height)))
      const fraction = Math.max(0, Math.min(1, (value - min) / (max - min)))
      const x = box.left + thumbWidth / 2 + fraction * (box.width - thumbWidth)
      const y = box.top + box.height / 2
      const count = Math.min(4, Math.max(1, Math.ceil(Math.abs(value - previous) / (max - min) * 20)))
      emit(x, y, value > previous ? -1 : 1, 0, count)
    }

    document.addEventListener('scroll', onScroll, { capture: true, passive: true })
    document.addEventListener('pointerdown', rememberRangeValue, { capture: true, passive: true })
    document.addEventListener('focusin', rememberRangeValue, true)
    document.addEventListener('input', onRangeInput, true)
    window.addEventListener('resize', resize)
    return () => {
      document.removeEventListener('scroll', onScroll, { capture: true })
      document.removeEventListener('pointerdown', rememberRangeValue, { capture: true })
      document.removeEventListener('focusin', rememberRangeValue, true)
      document.removeEventListener('input', onRangeInput, true)
      window.removeEventListener('resize', resize)
      cancelAnimationFrame(raf)
    }
  })
</script>

<canvas bind:this={canvas} class="scroll-sparks" aria-hidden="true"></canvas>

<style>
  .scroll-sparks {
    position: fixed;
    inset: 0;
    z-index: 100;
    pointer-events: none;
    image-rendering: pixelated;
  }
</style>
