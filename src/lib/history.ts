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

  execute(command: HistoryCommand): void {
    command.do()
    const last = this.undoStack.at(-1)
    if (command.key && last?.key === command.key && this.redoStack.length === 0) {
      this.undoStack[this.undoStack.length - 1] = { key: command.key, do: command.do, undo: last.undo }
      return
    }
    this.undoStack.push(command)
    this.redoStack.length = 0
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
