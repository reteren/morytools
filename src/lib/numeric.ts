// Number fields that take arithmetic: "2000/2", "2000*2", "1920+64", "(1080-40)*2".
// Fields are text inputs with `use:numeric` and read their value with
// `evalNumber`; ArrowUp / ArrowDown keep stepping like a number input.

/**
 * Evaluates `+ - * /` with parentheses and unary minus. `\`, `÷` also divide,
 * `x`, `х`, `×` also multiply, a comma is a decimal point. NaN when the text
 * is empty, not arithmetic, or the result is not finite (division by zero).
 */
export function evalNumber(text: string): number {
  const src = text.replace(/\s+/g, '').replace(/,/g, '.').toLowerCase()
  let i = 0

  function expr(): number {
    let v = term()
    while (src[i] === '+' || src[i] === '-') v = src[i++] === '+' ? v + term() : v - term()
    return v
  }

  function term(): number {
    let v = factor()
    for (;;) {
      const op = src[i]
      if (op === '*' || op === 'x' || op === 'х' || op === '×') {
        i++
        v *= factor()
      } else if (op === '/' || op === '\\' || op === '÷') {
        i++
        v /= factor()
      } else return v
    }
  }

  function factor(): number {
    if (src[i] === '-') {
      i++
      return -factor()
    }
    if (src[i] === '+') {
      i++
      return factor()
    }
    if (src[i] === '(') {
      i++
      const v = expr()
      if (src[i++] !== ')') return NaN
      return v
    }
    const m = /^(\d+\.?\d*|\.\d+)(e[+-]?\d+)?/.exec(src.slice(i))
    if (!m) return NaN
    i += m[0].length
    return Number(m[0])
  }

  if (src === '') return NaN
  const v = expr()
  return i === src.length && Number.isFinite(v) ? v : NaN
}

/** Drops float noise: 0.1+0.2 shows as 0.3. */
function tidy(v: number): string {
  return String(Math.round(v * 1e6) / 1e6)
}

function attr(node: HTMLInputElement, name: string): number {
  const v = Number(node.getAttribute(name) ?? NaN)
  return node.hasAttribute(name) && Number.isFinite(v) ? v : NaN
}

/**
 * Svelte action for a text input holding a number. On change the expression
 * is replaced by its result before the field's own handler runs (that one is
 * delegated to the root, this listener sits on the input). Arrows step by the
 * `step` attribute (Shift: ten steps) within `min` / `max`.
 */
export function numeric(node: HTMLInputElement) {
  function change(): void {
    const v = evalNumber(node.value)
    if (Number.isFinite(v)) node.value = tidy(v)
  }

  function key(e: KeyboardEvent): void {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
    e.preventDefault()
    const now = evalNumber(node.value)
    const step = (Number.isFinite(attr(node, 'step')) ? attr(node, 'step') : 1) * (e.shiftKey ? 10 : 1)
    let v = (Number.isFinite(now) ? now : 0) + (e.key === 'ArrowUp' ? step : -step)
    if (Number.isFinite(attr(node, 'min'))) v = Math.max(attr(node, 'min'), v)
    if (Number.isFinite(attr(node, 'max'))) v = Math.min(attr(node, 'max'), v)
    node.value = tidy(v)
    node.dispatchEvent(new Event('change', { bubbles: true }))
  }

  node.addEventListener('change', change)
  node.addEventListener('keydown', key)
  return {
    destroy() {
      node.removeEventListener('change', change)
      node.removeEventListener('keydown', key)
    },
  }
}
