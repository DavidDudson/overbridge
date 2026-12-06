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
    }
  }
}
