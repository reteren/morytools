<!--
  Resize handles round the window (2.3.9, D-058). The window has no system
  frame (`decorations: false`); Tauri's own resizing for such a window only
  catches the top edge itself and leaves the other edges to the shadow
  outside the window, which on tool pages missed the bottom edge (author).
  These thin strips lie over the frame girders on every page, show the
  resize cursor and hand the drag to Windows. Off while maximized or full
  screen. The minimum window size is set in Rust together with the page zoom
  for small screens (`src-tauri/src/ui_scale.rs`, D-098).
-->
<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window'

  type ResizeDirection = Parameters<ReturnType<typeof getCurrentWindow>['startResizeDragging']>[0]

  const win = getCurrentWindow()
  let free = $state(true)

  async function sync(): Promise<void> {
    free = !(await win.isMaximized()) && !(await win.isFullscreen())
  }

  $effect(() => {
    void sync()
    const off = win.onResized(() => void sync())
    return () => void off.then((f) => f())
  })

  const EDGES: { dir: ResizeDirection; cls: string }[] = [
    { dir: 'North', cls: 'n' },
    { dir: 'South', cls: 's' },
    { dir: 'West', cls: 'w' },
    { dir: 'East', cls: 'e' },
    { dir: 'NorthWest', cls: 'nw' },
    { dir: 'NorthEast', cls: 'ne' },
    { dir: 'SouthWest', cls: 'sw' },
    { dir: 'SouthEast', cls: 'se' },
  ]

  function start(e: PointerEvent, dir: ResizeDirection): void {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    void win.startResizeDragging(dir)
  }
</script>

{#if free}
  {#each EDGES as edge (edge.cls)}
    <div class="edge {edge.cls}" aria-hidden="true" onpointerdown={(e) => start(e, edge.dir)}></div>
  {/each}
{/if}

<style>
  .edge {
    position: fixed;
    z-index: 10000;
  }

  .n,
  .s {
    left: 12px;
    right: 12px;
    height: 5px;
    cursor: ns-resize;
  }

  .n {
    top: 0;
  }

  .s {
    bottom: 0;
  }

  .w,
  .e {
    top: 12px;
    bottom: 12px;
    width: 5px;
    cursor: ew-resize;
  }

  .w {
    left: 0;
  }

  .e {
    right: 0;
  }

  .nw,
  .ne,
  .sw,
  .se {
    width: 12px;
    height: 12px;
  }

  .nw {
    top: 0;
    left: 0;
    cursor: nwse-resize;
  }

  .se {
    right: 0;
    bottom: 0;
    cursor: nwse-resize;
  }

  .ne {
    top: 0;
    right: 0;
    cursor: nesw-resize;
  }

  .sw {
    bottom: 0;
    left: 0;
    cursor: nesw-resize;
  }
</style>
