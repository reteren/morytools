<!--
  The app's saw, spinning, throwing sparks. Used wherever something is being
  worked on: on the leading edge of every progress bar (JobProgress) and alone
  as a busy indicator. Sparks are drawn on a canvas that may spill outside the
  saw (`spill`), pixel squares under gravity, white-hot to orange to gone.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import saw from '../../assets/foundry/saw.png'

  let {
    size = 28,
    spinning = true,
    /** How far the sparks may fly outside the saw, in px. */
    spill = 64,
    /** Direction the sparks are thrown, in degrees (0 = right, 90 = down). */
    throwAngle = 200,
  }: { size?: number; spinning?: boolean; spill?: number; throwAngle?: number } = $props()

  let canvas: HTMLCanvasElement | undefined = $state()

  type Spark = { x: number; y: number; vx: number; vy: number; life: number; max: number }

  onMount(() => {
    const cv = canvas
    if (!cv) return
    const ctx = cv.getContext('2d')
    if (!ctx) return
    const reduced = () => document.documentElement.classList.contains('reduced-motion')
    const css = getComputedStyle(document.documentElement)
    const core = css.getPropertyValue('--spark-core').trim() || '#fff3c4'
    const spark = css.getPropertyValue('--spark').trim() || '#ffc35c'
    const hot = css.getPropertyValue('--hot').trim() || '#ff7a1a'

    const sparks: Spark[] = []
    let raf = 0
    let last = performance.now()
    let carry = 0

    const frame = (now: number) => {
      raf = requestAnimationFrame(frame)
      const dt = Math.min(0.05, (now - last) / 1000)
      last = now
      const w = cv.width
      const h = cv.height
      ctx.clearRect(0, 0, w, h)
      if (!spinning || reduced()) {
        sparks.length = 0
        return
      }
      // Where the teeth bite: low on the trailing (left) side of the blade.
      const ox = w / 2 - size * 0.32
      const oy = h / 2 + size * 0.22
      carry += dt * 120
      while (carry >= 1) {
        carry -= 1
        const a = ((throwAngle + (Math.random() - 0.5) * 80) * Math.PI) / 180
        const v = 90 + Math.random() * 190
        const max = 0.3 + Math.random() * 0.55
        sparks.push({ x: ox + (Math.random() - 0.5) * 4, y: oy, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 70, life: max, max })
      }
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
        const px = k > 0.75 ? 3 : k > 0.35 ? 2 : 1
        // Snap to the 2 px grid: sparks are part of the low-res world.
        ctx.fillRect(Math.round(s.x / 2) * 2, Math.round(s.y / 2) * 2, px, px)
        // A short streak behind fast sparks.
        if (k > 0.5) {
          ctx.globalAlpha *= 0.5
          ctx.fillRect(Math.round((s.x - s.vx * 0.02) / 2) * 2, Math.round((s.y - s.vy * 0.02) / 2) * 2, 2, 2)
        }
      }
      ctx.globalAlpha = 1
    }
    raf = requestAnimationFrame(frame)
    return () => cancelAnimationFrame(raf)
  })
</script>

<span class="saw-spinner" style:--size="{size}px" style:--spill="{spill}px" aria-hidden="true">
  <canvas bind:this={canvas} width={size + spill * 2} height={size + spill * 2}></canvas>
  <img src={saw} alt="" class:spinning width={size} height={size} draggable="false" />
</span>

<style>
  .saw-spinner {
    position: relative;
    display: inline-block;
    width: var(--size);
    height: var(--size);
    flex: none;
  }

  canvas {
    position: absolute;
    left: calc(var(--spill) * -1);
    top: calc(var(--spill) * -1);
    pointer-events: none;
    image-rendering: pixelated;
  }

  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    filter: drop-shadow(1px 2px 0 rgb(0 0 0 / 0.45));
  }

  .spinning {
    animation: spin 0.45s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
