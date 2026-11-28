/**
 * `use:floating={{ x, y }}`: a pop-up (right-click menu, tool flyout) that
 * lives on <body> and stays inside the window.
 *
 * Written inside a tool, a pop-up belongs to its panel's stacking context (a
 * rusted plate is `isolation: isolate`): the window frame, drawn after the
 * page, covered it, and a menu taller than the room below the cursor ran
 * under the bottom girder (3.3.4, author: "a right-click menu must be above
 * everything, the frame too"). On <body> nothing of the tool can reach it,
 * as with Dropdown's list. It is placed by its real size, not a guess.
 */
export interface FloatAt {
  x: number
  y: number
  /**
   * Too close to the right or bottom edge: open to the left of or above the
   * point, as Windows does with a context menu. Off: slide back inside.
   */
  flip?: boolean
}

/** Room kept between a pop-up and the window's edge. */
const MARGIN = 4

/** Where a `w` × `h` pop-up asked for at `at` goes in a `vw` × `vh` window. */
export function placeFloating(at: FloatAt, w: number, h: number, vw: number, vh: number): { left: number; top: number } {
  const axis = (p: number, size: number, room: number): number => {
    const last = room - size - MARGIN
    if (p <= last) return Math.max(MARGIN, p)
    if (at.flip && p - size >= MARGIN) return p - size
    return Math.max(MARGIN, last)
  }
  return { left: axis(at.x, w, vw), top: axis(at.y, h, vh) }
}

export function floating(node: HTMLElement, at: FloatAt): { update: (next: FloatAt) => void; destroy: () => void } {
  // The tool the pop-up was written in: when that tool is hidden (another tab
  // is up, D-053) the pop-up hides with it instead of hanging over the next.
  const home = node.parentElement
  document.body.appendChild(node)
  let wanted = at

  const place = (): void => {
    node.style.visibility = home && home.getClientRects().length === 0 ? 'hidden' : ''
    const { left, top } = placeFloating(wanted, node.offsetWidth, node.offsetHeight, window.innerWidth, window.innerHeight)
    node.style.left = `${left}px`
    node.style.top = `${top}px`
  }

  place()
  // Its own size (items that come and go) and its tool being shown or hidden.
  const watch = new ResizeObserver(place)
  watch.observe(node)
  if (home) watch.observe(home)
  window.addEventListener('resize', place)

  return {
    update(next: FloatAt) {
      wanted = next
      place()
    },
    destroy() {
      watch.disconnect()
      window.removeEventListener('resize', place)
      node.remove()
    },
  }
}
