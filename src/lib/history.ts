/** A tool-local stack of reversible user actions. */
export interface HistoryCommand {
  do(): void
  undo(): void
  /**
   * Commands with the same key in a row are one step (typing a text: one
   * undo takes back the whole edit, not a letter).
   */
  key?: string
}

export class History {
  private readonly undoStack: HistoryCommand[] = []
  private readonly redoStack: HistoryCommand[] = []

  /** `limit`: the oldest steps are dropped past it (the Editor keeps pixel copies). */
  constructor(private readonly limit = Infinity) {}

  execute(command: HistoryCommand): void {
    command.do()
    const last = this.undoStack.at(-1)
    if (command.key && last?.key === command.key && this.redoStack.length === 0) {
      this.undoStack[this.undoStack.length - 1] = { key: command.key, do: command.do, undo: last.undo }
      return
    }
    this.undoStack.push(command)
    if (this.undoStack.length > this.limit) this.undoStack.shift()
    this.redoStack.length = 0
  }

  get canUndo(): boolean {
    return this.undoStack.length > 0
  }

  get canRedo(): boolean {
    return this.redoStack.length > 0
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

  clear(): void {
    this.undoStack.length = 0
    this.redoStack.length = 0
  }
}
