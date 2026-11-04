/**
 * The batch queue in the window (Phase 12, `docs/ARCHITECTURE.md`): runs a
 * tool over many files, each in its lane (processor, graphics card, the
 * shared model, FFmpeg, a pack that must run alone) with the lane sizes
 * Rust reports for this machine (`batch_plan`, `mory_core::batch`). The
 * lanes run side by side. Pause lets the running files finish and starts no
 * new ones; Cancel also stops the running ones. At the end a report:
 * done, failed (and why), skipped, cancelled, time, size before → after.
 *
 * A tool hands in one task per file; the task does the work through the
 * tool's own IPC command and says how it went. Cancelling the running jobs
 * is the tool's business too (`onCancel`), it already knows their ids.
 */
import * as ipc from './ipc'
import type { Lane, MoryError, ToolId } from './types'

export type Outcome =
  | { kind: 'done'; bytesIn?: number; bytesOut?: number }
  | { kind: 'failed'; error: MoryError }
  | { kind: 'skipped'; reason?: MoryError }
  | { kind: 'cancelled' }

export interface BatchTask {
  name: string
  path: string
  /** The Converter's target format: it picks the lane. */
  target?: string | null
  run: () => Promise<Outcome>
}

export interface Failure {
  name: string
  error: MoryError
}

/** Shared by every tool for the session: save each result as it is done. */
export const batchPrefs = $state({ saveAsDone: false })

export class Batch {
  readonly tool: ToolId
  total = $state(0)
  done = $state(0)
  failed = $state(0)
  skipped = $state(0)
  cancelled = $state(0)
  running = $state(0)
  paused = $state(false)
  stopping = $state(false)
  finished = $state(false)
  elapsedMs = $state(0)
  bytesIn = $state(0)
  bytesOut = $state(0)
  failures = $state<Failure[]>([])

  private queues = new Map<Lane, BatchTask[]>()
  private busy = new Map<Lane, number>()
  private capacity: Partial<Record<Lane, number>> = {}
  private startedAt = 0
  private settle: (() => void) | null = null
  private readonly onCancel: () => void

  constructor(tool: ToolId, onCancel: () => void) {
    this.tool = tool
    this.onCancel = onCancel
  }

  get finishedCount(): number {
    return this.done + this.failed + this.skipped + this.cancelled
  }

  get fraction(): number {
    return this.total === 0 ? 0 : this.finishedCount / this.total
  }

  /** Runs every task; resolves when all are done, failed or cancelled. */
  async run(tasks: BatchTask[]): Promise<void> {
    this.total = tasks.length
    this.startedAt = performance.now()
    if (tasks.length === 0) {
      this.finish()
      return
    }
    let lanes: Lane[]
    try {
      const plan = await ipc.batchPlan(
        this.tool,
        tasks.map((t) => ({ path: t.path, target: t.target ?? null })),
      )
      lanes = plan.lanes
      this.capacity = plan.capacity
    } catch {
      // Without a plan everything runs one at a time: slow, never wrong.
      lanes = tasks.map(() => 'single' as Lane)
      this.capacity = { single: 1 }
    }
    tasks.forEach((task, i) => {
      const lane = lanes[i] ?? 'single'
      const queue = this.queues.get(lane) ?? []
      queue.push(task)
      this.queues.set(lane, queue)
    })
    const all = new Promise<void>((resolve) => (this.settle = resolve))
    this.pump()
    await all
  }

  pause(): void {
    if (!this.finished && !this.stopping) this.paused = true
  }

  resume(): void {
    if (!this.paused) return
    this.paused = false
    this.pump()
  }

  /** Stops starting files, cancels the running ones; the rest count as cancelled. */
  cancel(): void {
    if (this.finished || this.stopping) return
    this.stopping = true
    this.paused = false
    for (const queue of this.queues.values()) {
      this.cancelled += queue.length
      queue.length = 0
    }
    this.onCancel()
    this.checkEnd()
  }

  private pump(): void {
    if (this.paused || this.stopping) {
      // Nothing new starts, but the last running file may have just ended.
      this.checkEnd()
      return
    }
    for (const [lane, queue] of this.queues) {
      const cap = Math.max(1, this.capacity[lane] ?? 1)
      while (queue.length > 0 && (this.busy.get(lane) ?? 0) < cap) {
        const task = queue.shift()!
        this.busy.set(lane, (this.busy.get(lane) ?? 0) + 1)
        this.running++
        void this.start(lane, task)
      }
    }
    this.checkEnd()
  }

  private async start(lane: Lane, task: BatchTask): Promise<void> {
    let outcome: Outcome
    try {
      outcome = await task.run()
    } catch (e) {
      outcome = { kind: 'failed', error: ipc.asMoryError(e) }
    }
    this.busy.set(lane, (this.busy.get(lane) ?? 1) - 1)
    this.running--
    switch (outcome.kind) {
      case 'done':
        this.done++
        this.bytesIn += outcome.bytesIn ?? 0
        this.bytesOut += outcome.bytesOut ?? 0
        break
      case 'failed':
        this.failed++
        this.failures.push({ name: task.name, error: outcome.error })
        break
      case 'skipped':
        this.skipped++
        break
      case 'cancelled':
        this.cancelled++
        break
    }
    this.pump()
  }

  private checkEnd(): void {
    if (this.finished || this.running > 0) return
    const left = [...this.queues.values()].some((q) => q.length > 0)
    if (left && !this.stopping) return
    this.finish()
  }

  private finish(): void {
    this.finished = true
    this.paused = false
    this.elapsedMs = performance.now() - this.startedAt
    this.settle?.()
    this.settle = null
  }
}
