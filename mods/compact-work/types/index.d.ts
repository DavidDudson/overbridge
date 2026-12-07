export type FileChange = {
  path: string
  rel: string
  kind: 'update' | 'create' | 'delete'
  added: number
  removed: number
}

/** What the main loop did in one turn, keyed by the duration its closing line shows. */
export type TurnSummary = {
  durationMs: number
  /** When the turn began (ms since the epoch): the key of its recorded start in overbridge's turn ring. */
  startedAt?: number
  tools: number
  failed: number
  files: string[]
  git: string[]
  /** Which main-loop turn this was, counted by the mod's turn tracker; absent on a summary stored before it. */
  turnNumber?: number
  /** Calls per tool. */
  uses?: Record<string, number>
  /** Lines the turn's file changes added and removed. */
  added?: number
  removed?: number
}

export type Todo = {
  content: string
  activeForm: string
  status: 'pending' | 'in_progress' | 'completed'
}

declare module 'claude-code' {
  interface PluginState {
    'compact-work': {
      files: Shaped<FileChange[]>
      todos: Shaped<Todo[]>
      turn: Shaped<Omit<TurnSummary, 'durationMs'>>
      turns: Shaped<TurnSummary[]>
      /** The main-loop turn running or ran last; rows of earlier turns collapse. */
      currentTurn: Shaped<number>
      /** How long each tool call took, one member per tool_use_id. */
      callMs: Shaped<number>
    }
  }
}
