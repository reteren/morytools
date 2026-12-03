// Pinch on a Mac trackpad. WebKit reports it as its own `gesture*` events;
// other engines send Ctrl+wheel, which the wheel handlers already get.

interface GestureEvent extends UIEvent {
  scale: number
  clientX: number
  clientY: number
}

/** Svelte action: `onPinch` gets the zoom step since the last event and the pointer's place. */
export function pinch(
  node: HTMLElement,
  onPinch: (factor: number, clientX: number, clientY: number) => void,
): { destroy: () => void } {
  let last = 1

  const start = (e: Event): void => {
    e.preventDefault()
    last = 1
  }
  const change = (e: Event): void => {
    e.preventDefault()
    const g = e as GestureEvent
    if (!(g.scale > 0)) return
    onPinch(g.scale / last, g.clientX, g.clientY)
    last = g.scale
  }
  const end = (e: Event): void => e.preventDefault()

  node.addEventListener('gesturestart', start)
  node.addEventListener('gesturechange', change)
  node.addEventListener('gestureend', end)
  return {
    destroy: () => {
      node.removeEventListener('gesturestart', start)
      node.removeEventListener('gesturechange', change)
      node.removeEventListener('gestureend', end)
    },
  }
}
