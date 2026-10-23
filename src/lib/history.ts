/** A tool-local stack of reversible user actions. */
export interface HistoryCommand {
  do(): void
  undo(): void
}

export class History {
  private readonly undoStack: HistoryCommand[] = []
  private readonly redoStack: HistoryCommand[] = []

  execute(command: HistoryCommand): void {
    command.do()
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
