<!--
  A player in the program's own iron instead of the WebView's grey pill
  (3.2.0, author: "style the playback slider like the program"): a lamp key
  for play, the time on a small LCD, the seek and volume on the usual
  sliders with a hot fill, full screen for video. Click the picture to play
  or pause it, double-click for full screen.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { formatDuration } from '../format'
  import Icon from './Icon.svelte'

  let { src, poster = null, video = true }: { src: string; poster?: string | null; video?: boolean } = $props()

  const PLAY = 'M7 4.5v15l12-7.5z'
  const PAUSE = 'M8 5v14M16 5v14'
  const SOUND = 'M4 9.5h3.5L12 6v12l-4.5-3.5H4zM15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11'
  const MUTED = 'M4 9.5h3.5L12 6v12l-4.5-3.5H4zM16 9.5l5 5M21 9.5l-5 5'
  const FULL = 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5'

  let media: HTMLMediaElement | undefined = $state()
  let box: HTMLDivElement | undefined = $state()
  let paused = $state(true)
  let time = $state(0)
  let duration = $state(0)
  let volume = $state(1)
  let muted = $state(false)
  let seeking = false
  let frame = 0

  const progress = $derived(duration > 0 ? Math.min(1, time / duration) : 0)

  // A new file starts from the beginning, stopped.
  $effect(() => {
    void src
    paused = true
    time = 0
    duration = 0
  })

  /** The slider follows every frame while playing, not the 4 Hz timeupdate. */
  function follow(): void {
    cancelAnimationFrame(frame)
    const step = (): void => {
      if (!media || media.paused) return
      if (!seeking) time = media.currentTime
      frame = requestAnimationFrame(step)
    }
    frame = requestAnimationFrame(step)
  }

  $effect(() => () => cancelAnimationFrame(frame))

  function toggle(): void {
    if (!media) return
    if (media.paused) void media.play().catch(() => {})
    else media.pause()
  }

  function seek(e: Event & { currentTarget: HTMLInputElement }): void {
    seeking = true
    time = e.currentTarget.valueAsNumber
    if (media) media.currentTime = time
  }

  function setVolume(e: Event & { currentTarget: HTMLInputElement }): void {
    if (!media) return
    media.volume = e.currentTarget.valueAsNumber
    media.muted = media.volume === 0
  }

  function full(): void {
    if (!box) return
    if (document.fullscreenElement) void document.exitFullscreen()
    else void box.requestFullscreen().catch(() => {})
  }

  function onKey(e: KeyboardEvent): void {
    if (e.target instanceof HTMLInputElement && e.key !== ' ') return
    if (e.key === ' ' || e.key === 'k') toggle()
    else if (e.key === 'f' && video) full()
    else return
    e.preventDefault()
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="player" class:audio={!video} bind:this={box} onkeydown={onKey}>
  {#if video}
    <!-- svelte-ignore a11y_media_has_caption, a11y_click_events_have_key_events -->
    <video
      bind:this={media}
      {src}
      poster={poster ?? undefined}
      preload="metadata"
      onclick={toggle}
      ondblclick={full}
      onplay={() => {
        paused = false
        follow()
      }}
      onpause={() => (paused = true)}
      onended={() => (paused = true)}
      onloadedmetadata={(e) => (duration = e.currentTarget.duration || 0)}
      ondurationchange={(e) => (duration = e.currentTarget.duration || 0)}
      ontimeupdate={(e) => !seeking && (time = e.currentTarget.currentTime)}
      onvolumechange={(e) => {
        volume = e.currentTarget.volume
        muted = e.currentTarget.muted
      }}
    ></video>
  {:else}
    <!-- svelte-ignore a11y_media_has_caption -->
    <audio
      bind:this={media}
      {src}
      preload="metadata"
      onplay={() => {
        paused = false
        follow()
      }}
      onpause={() => (paused = true)}
      onended={() => (paused = true)}
      onloadedmetadata={(e) => (duration = e.currentTarget.duration || 0)}
      ondurationchange={(e) => (duration = e.currentTarget.duration || 0)}
      ontimeupdate={(e) => !seeking && (time = e.currentTarget.currentTime)}
      onvolumechange={(e) => {
        volume = e.currentTarget.volume
        muted = e.currentTarget.muted
      }}
    ></audio>
  {/if}

  <div class="controls plate">
    <button class="btn primary play" title={paused ? t('player.play') : t('player.pause')} aria-label={paused ? t('player.play') : t('player.pause')} onclick={toggle}>
      <Icon d={paused ? PLAY : PAUSE} size={14} />
    </button>
    <span class="clock well" aria-hidden="true">{formatDuration(time * 1000)} / {formatDuration(duration * 1000)}</span>
    <input
      class="seek"
      type="range"
      min="0"
      max={duration || 1}
      step="any"
      value={time}
      disabled={!duration}
      style:--p="{progress * 100}%"
      aria-label={t('player.seek')}
      oninput={seek}
      onchange={() => (seeking = false)}
      onpointerup={() => (seeking = false)}
    />
    <button class="btn ghost icon" title={muted ? t('player.unmute') : t('player.mute')} aria-label={muted ? t('player.unmute') : t('player.mute')} onclick={() => media && (media.muted = !media.muted)}>
      <Icon d={muted || volume === 0 ? MUTED : SOUND} size={16} />
    </button>
    <input
      class="volume"
      type="range"
      min="0"
      max="1"
      step="0.01"
      value={muted ? 0 : volume}
      style:--p="{(muted ? 0 : volume) * 100}%"
      aria-label={t('player.volume')}
      oninput={setVolume}
    />
    {#if video}
      <button class="btn ghost icon" title={t('player.fullscreen')} aria-label={t('player.fullscreen')} onclick={full}>
        <Icon d={FULL} size={16} />
      </button>
    {/if}
  </div>
</div>

<style>
  .player {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 0;
    max-height: 100%;
  }

  video {
    flex: 1 1 auto;
    min-height: 0;
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    background: var(--well-0);
    box-shadow: var(--sunken);
    cursor: pointer;
  }

  /* The bar is a small plate of its own (3.2.1, author: "a light frame and
     light rust on the panel"): a groove pressed in 3 px from the edge makes
     the frame, the keys' shallow crust at half strength creeps in from the
     edges, and the plate casts a shadow on the well like a key does. */
  .controls {
    display: flex;
    flex: none;
    align-items: center;
    gap: 10px;
    width: min(640px, 100%);
    padding: 7px 10px;
    isolation: isolate;
    box-shadow:
      var(--raised),
      2px 3px 0 rgb(0 0 0 / 0.32);
  }

  .controls::before,
  .controls::after {
    content: '';
    position: absolute;
    pointer-events: none;
  }

  .controls::before {
    inset: 0;
    z-index: -1;
    background:
      var(--tx-key-rust-t) -61px top / 384px 16px repeat-x,
      var(--tx-key-rust-b) -203px bottom / 384px 16px repeat-x,
      var(--tx-key-rust-l) left -203px / 16px 384px repeat-y,
      var(--tx-key-rust-r) right -61px / 16px 384px repeat-y;
    opacity: 0.75;
  }

  .controls::after {
    inset: 3px;
    box-shadow:
      inset 1px 1px 0 var(--steel-1),
      inset -1px -1px 0 var(--steel-4);
  }

  .audio .controls {
    width: min(480px, 100%);
  }

  .play {
    display: inline-grid;
    place-items: center;
    width: 34px;
    height: 28px;
    padding: 0;
  }

  .icon {
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
  }

  /* The time on a small LCD, like the progress readouts. */
  .clock {
    flex: none;
    padding: 3px 8px;
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    color: var(--hazard);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .seek {
    flex: 1;
    min-width: 60px;
  }

  .volume {
    flex: none;
    width: 70px;
  }

  /* What has played glows hot, the rest stays a dark slot. */
  .seek::-webkit-slider-runnable-track,
  .volume::-webkit-slider-runnable-track {
    background: linear-gradient(to right, var(--hot) var(--p), var(--well-0) var(--p));
  }

  .player:fullscreen {
    justify-content: center;
    background: var(--well-0);
  }

  .player:fullscreen video {
    box-shadow: none;
  }

  /* Simple is flat: no groove, no cast shadow (its rust tokens are none). */
  :global(:root[data-design='simple']) .controls {
    box-shadow: var(--raised);
  }

  :global(:root[data-design='simple']) .controls::after {
    display: none;
  }
</style>
