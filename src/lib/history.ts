/** A tool-local stack of reversible user actions. */
export interface HistoryCommand {
  do(): void
  undo(): void
  /**
   * Commands with the same key in a row are one step (typing a text: one
   * undo takes back the whole edit, not a letter).
   */
  key?: string
  /** What the step is called in a history list ("Brush", "Deselect"). */
  label?: string
}

export class History {
  private readonly undoStack: HistoryCommand[] = []
  private readonly redoStack: HistoryCommand[] = []

  /**
   * Name given to the steps recorded from now on, unless a command brings its
   * own: the caller sets it where the user's action starts (a tool, a menu item).
   */
  label: string | null = null

  /** `limit`: the oldest steps are dropped past it (the Editor keeps pixel copies). */
  constructor(private readonly limit = Infinity) {}

  execute(command: HistoryCommand): void {
    command.do()
    const label = command.label ?? this.label ?? undefined
    const last = this.undoStack.at(-1)
    if (command.key && last?.key === command.key && this.redoStack.length === 0) {
      this.undoStack[this.undoStack.length - 1] = { key: command.key, label: last.label, do: command.do, undo: last.undo }
      return
    }
    this.undoStack.push({ ...command, label })
    if (this.undoStack.length > this.limit) this.undoStack.shift()
    this.redoStack.length = 0
  }

  get canUndo(): boolean {
    return this.undoStack.length > 0
  }

  get canRedo(): boolean {
    return this.redoStack.length > 0
  }

  /** Every step, oldest first: the done ones, then the undone ones that redo would bring back. */
  get steps(): { label: string | undefined }[] {
    return [...this.undoStack, ...[...this.redoStack].reverse()].map((c) => ({ label: c.label }))
  }

  /** How many of `steps` are done: 0 is the state before the first one. */
  get position(): number {
    return this.undoStack.length
  }

  undo(): boolean {
    const command = this.undoStack.pop()
    if (!command) return false
    command.undo()
    this.redoStack.push(command)
    return true
  }

  redo(): boolean {
    const command = this.redoStack.pop()
    if (!command) return false
    command.do()
    this.undoStack.push(command)
    return true
  }

  /** Undoes or redoes until `position` steps are done. */
  goTo(position: number): void {
    while (this.undoStack.length > position && this.undo());
    while (this.undoStack.length < position && this.redo());
  }

  clear(): void {
    this.undoStack.length = 0
    this.redoStack.length = 0
  }
}
