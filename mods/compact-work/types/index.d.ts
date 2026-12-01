export type FileChange = {
  path: string
  rel: string
  kind: 'update' | 'create' | 'delete'
  added: number
  removed: number
}

export type Todo = {
  content: string
  activeForm: string
  status: 'pending' | 'in_progress' | 'completed'
}

declare module 'claude-code' {
  interface PluginState {
    'compact-work': {
      outcome: string | null
      files: Shaped<FileChange[]>
      todos: Shaped<Todo[]>
    }
  }
}
