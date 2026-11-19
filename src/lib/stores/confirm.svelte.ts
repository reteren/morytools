// In-app yes/no questions (3.0.6, author: the Windows message box "looks very
// strange" next to the program). Same call shape as plugin-dialog's `ask`,
// drawn by ConfirmDialog.svelte in the program's own skin, Foundry or Simple.

export interface ConfirmOptions {
  /** The yes key's label; defaults to OK. */
  okLabel?: string
  /** The no key's label; defaults to Cancel. */
  cancelLabel?: string
  /** `warning`: the question may lose work; the lamp is lit. */
  kind?: 'info' | 'warning'
  title?: string
}

interface Pending extends ConfirmOptions {
  message: string
  resolve: (yes: boolean) => void
}

export const confirmState = $state<{ current: Pending | null }>({ current: null })

/** Asks; resolves true for yes, false for no, Esc or a click outside. */
export function confirm(message: string, options: ConfirmOptions = {}): Promise<boolean> {
  // A question already open is answered "no": only one at a time.
  confirmState.current?.resolve(false)
  return new Promise((resolve) => {
    confirmState.current = {
      ...options,
      message,
      resolve: (yes) => {
        confirmState.current = null
        resolve(yes)
      },
    }
  })
}
