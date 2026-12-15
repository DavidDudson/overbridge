import type { FileChange, TurnSummary } from '../types'

/** A tool's input or result as the engine hands it over: shapes vary by tool and build. */
export type Input = Record<string, any>

/** A call's input as a record, empty when it has none. */
export const inputOf = (raw: unknown): Input => (raw ?? {}) as Input

/** The tools a row knows by name. */
export const ToolName = {
  Agent: 'Agent',
  AskUserQuestion: 'AskUserQuestion',
  Bash: 'Bash',
  Edit: 'Edit',
  Glob: 'Glob',
  Grep: 'Grep',
  MultiEdit: 'MultiEdit',
  NotebookEdit: 'NotebookEdit',
  Poll: 'Poll',
  Read: 'Read',
  Repl: 'REPL',
  Skill: 'Skill',
  Task: 'Task',
  TodoWrite: 'TodoWrite',
  ToolSearch: 'ToolSearch',
  WebFetch: 'WebFetch',
  WebSearch: 'WebSearch',
  Write: 'Write',
} as const
export type ToolName = (typeof ToolName)[keyof typeof ToolName]

export const ChangeKind = { Update: 'update', Create: 'create', Delete: 'delete' } as const satisfies Record<string, FileChange['kind']>
export type ChangeKind = (typeof ChangeKind)[keyof typeof ChangeKind]

/** How a finished call went, for the row's glyph and colour. */
export const Outcome = { Running: 'running', Ok: 'ok', Warn: 'warn', Failed: 'failed' } as const
export type Outcome = (typeof Outcome)[keyof typeof Outcome]

/** One tool call as a row or group sees it. */
export type Call = {
  tool: string
  input: unknown
  output?: unknown
  isRunning: boolean
  isErrored: boolean
  isInterrupted: boolean
}

const EDIT_TOOLS: ReadonlySet<string> = new Set([ToolName.Edit, ToolName.Write, ToolName.MultiEdit, ToolName.NotebookEdit])
const PATH_MAX_CHARS = 60
const TARGET_CHARS = 70
const GROUP_TARGET_CHARS = 30
const GROUP_TARGETS = 2

export const isEditTool = (tool: string): boolean => EDIT_TOOLS.has(tool)

export const clip = (s: unknown, n = 80): string => {
  const line = String(s ?? '').split('\n')[0]!.trim()
  return line.length > n ? line.slice(0, n - 1) + '…' : line
}

export const relTo = (cwd: string, path: string): string =>
  cwd && path.startsWith(cwd + '/') ? path.slice(cwd.length + 1) : path

export const absOf = (cwd: string, path: string): string =>
  path.startsWith('/') ? path : cwd + '/' + path

/** Cuts a path from the front, at a separator where it can, since the end names the file. */
export const truncatePath = (path: string, max = PATH_MAX_CHARS): string => {
  if (path.length <= max) {
    return path
  }
  const tail = path.slice(-(max - 1))
  const sep = tail.indexOf('/')
  return '…' + (sep > 0 && sep < tail.length - 1 ? tail.slice(sep) : tail)
}

const shortPath = (cwd: string, path: unknown): string => truncatePath(relTo(cwd, String(path ?? '')))

/** The folder and file name only (`hooks/summary.ts`), which is enough to place a file. */
export const folderFile = (path: string): string => path.split('/').filter(Boolean).slice(-2).join('/')

const baseName = (path: unknown): string => String(path ?? '').split('/').filter(Boolean).at(-1) ?? ''

const ANSI_RE = /\x1b\[[0-9;?]*[ -/]*[@-~]/g
const REMINDER_RE = /<system-reminder>[\s\S]*?<\/system-reminder>/g
const TAG_RE = /<\/?tool_use_error>/g

/** Tool output as a person reads it: no colour codes, injected reminders or error tags. */
export const cleanText = (text: string): string =>
  text.replace(REMINDER_RE, '').replace(ANSI_RE, '').replace(TAG_RE, '').trim()

const meaningfulLines = (text: string): string[] =>
  cleanText(text).split('\n').map(l => l.trim()).filter(Boolean)

const plural = (n: number, word: string, many = word + 's'): string => `${n} ${n === 1 ? word : many}`

const durationOf = (ms: number): string => {
  const seconds = Math.round(ms / 1000)
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`
}

const sizeOf = (bytes: number): string =>
  bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${Math.round(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`

const countPatch = (patch: unknown): { added: number; removed: number } => {
  const lines: string[] = Array.isArray(patch) ? patch.flatMap(h => (h?.lines ?? []) as string[]) : []
  return {
    added: lines.filter(l => l.startsWith('+')).length,
    removed: lines.filter(l => l.startsWith('-')).length,
  }
}

/** The change one finished Edit or Write made, from the tool's own result. */
export const changeOf = (tool: string, result: Input, cwd: string, input: Input): FileChange | undefined => {
  const raw = input.file_path ?? input.notebook_path ?? result.filePath
  if (!raw) {
    return undefined
  }
  const path = absOf(cwd, String(raw))
  const git = result.gitDiff
  const patch = countPatch(result.structuredPatch)
  const isCreate = tool === ToolName.Write && (result.type === 'create' || result.originalFile === null)
  const added = git?.additions ?? (isCreate ? String(result.content ?? '').replace(/\n$/, '').split('\n').length : patch.added)
  const removed = git?.deletions ?? patch.removed
  return { path, rel: relTo(cwd, path), kind: isCreate ? ChangeKind.Create : ChangeKind.Update, added, removed }
}

/** The files a Bash command changed, from the per-file diff the engine attaches; empty when it has none. */
export const bashChanges = (result: Input, cwd: string): FileChange[] => {
  const diff = result?.bashEditDiff
  if (!diff || diff.unavailable || diff.skipped || !Array.isArray(diff.files)) {
    return []
  }
  const shown: FileChange[] = (diff.files as Input[]).map(f => {
    const path = absOf(cwd, String(f.filePath))
    const { added, removed } = countPatch(f.hunks)
    const kind = f.deleted ? ChangeKind.Delete : f.created ? ChangeKind.Create : ChangeKind.Update
    return { path, rel: relTo(cwd, path), kind, added, removed }
  })
  const known = new Set(shown.map(f => f.path))
  const created = new Set<string>(((diff.createdFiles ?? []) as string[]).map(p => absOf(cwd, p)))
  const deleted = new Set<string>(((diff.deletedFiles ?? []) as string[]).map(p => absOf(cwd, p)))
  const rest: FileChange[] = ((diff.changedFiles ?? []) as string[])
    .map(p => absOf(cwd, p))
    .filter(p => !known.has(p))
    .map(p => ({
      path: p,
      rel: relTo(cwd, p),
      kind: deleted.has(p) ? ChangeKind.Delete : created.has(p) ? ChangeKind.Create : ChangeKind.Update,
      added: 0,
      removed: 0,
    }))
  return [...shown, ...rest]
}

/** git and gh work a Bash command did, in a few words each (`committed 1a2b3c4`, `PR #12 created`). */
export const gitEventsOf = (result: Input): string[] => {
  const op = result?.gitOperation
  if (!op) {
    return []
  }
  return [
    op.commit && `${op.commit.kind} ${String(op.commit.sha).slice(0, 7)}`,
    op.branch && `${op.branch.action} ${op.branch.ref}`,
    op.push && `pushed ${op.push.branch}`,
    op.pr && op.pr.changed !== false && `PR #${op.pr.number} ${op.pr.action}`,
  ].filter((s): s is string => Boolean(s))
}

const mcpName = (tool: string): string => tool.replace(/^mcp__.+?__/, '')

const toolSearchQuery = (query: string): string =>
  query.startsWith('select:')
    ? query.slice('select:'.length).split(',').map(n => mcpName(n.trim())).filter(Boolean).join(', ')
    : query

/** What kind of work a row's verb names; the row tints the verb by it. */
export const Tone = { Look: 'look', Change: 'change', Run: 'run', Agent: 'agent', Meta: 'meta' } as const
export type Tone = (typeof Tone)[keyof typeof Tone]

/** The call's verb, its target and the kind of work. */
export type Head = { verb: string; target: string; tone: Tone }

const TONE_OF: Partial<Record<string, Tone>> = {
  [ToolName.Read]: Tone.Look,
  [ToolName.Grep]: Tone.Look,
  [ToolName.Glob]: Tone.Look,
  [ToolName.WebFetch]: Tone.Look,
  [ToolName.WebSearch]: Tone.Look,
  [ToolName.Bash]: Tone.Run,
  [ToolName.Repl]: Tone.Run,
  [ToolName.Agent]: Tone.Agent,
  [ToolName.Task]: Tone.Agent,
  [ToolName.Edit]: Tone.Change,
  [ToolName.Write]: Tone.Change,
  [ToolName.MultiEdit]: Tone.Change,
  [ToolName.NotebookEdit]: Tone.Change,
}

export const toneOf = (tool: string): Tone => TONE_OF[tool] ?? Tone.Meta

const makeHead = (tool: string, verb: string, target: string): Head => ({ verb, target, tone: toneOf(tool) })

/** What the call is about: the tool's short name and its target. */
export const headOf = (tool: string, raw: unknown, cwd: string): Head => {
  const input = inputOf(raw)
  switch (tool) {
    case ToolName.Read:
      return makeHead(tool, 'Read', shortPath(cwd, input.file_path))
    case ToolName.Bash:
      return makeHead(tool, 'Bash', clip(input.description ?? input.command))
    case ToolName.Repl:
      return makeHead(tool, 'Run', clip(input.description ?? input.code))
    case ToolName.Grep:
      return makeHead(tool, 'Grep', `${clip(input.pattern, 50)}${input.path ? ' in ' + shortPath(cwd, input.path) : ''}`)
    case ToolName.Glob:
      return makeHead(tool, 'Glob', clip(input.pattern, 60))
    case ToolName.Agent:
    case ToolName.Task:
      return makeHead(tool, 'Agent', `${clip(input.description, TARGET_CHARS)}${input.subagent_type ? ` (${input.subagent_type})` : ''}`)
    case ToolName.Skill:
      return makeHead(tool, 'Skill', String(input.skill ?? ''))
    case ToolName.ToolSearch:
      return makeHead(tool, 'Load tools', clip(toolSearchQuery(String(input.query ?? '')), TARGET_CHARS))
    case ToolName.AskUserQuestion:
      return makeHead(tool, 'Ask', clip(input.questions?.[0]?.question, TARGET_CHARS))
    case ToolName.WebFetch:
      return makeHead(tool, 'Fetch', clip(input.url, TARGET_CHARS))
    case ToolName.WebSearch:
      return makeHead(tool, 'Search', clip(input.query, TARGET_CHARS))
    case ToolName.TodoWrite: {
      const todos = (input.todos ?? []) as { status: string; activeForm?: string }[]
      const current = todos.find(t => t.status === 'in_progress')
      const done = todos.filter(t => t.status === 'completed').length
      return makeHead(tool, 'Plan', `${done}/${todos.length}${current?.activeForm ? ' · ' + current.activeForm : ''}`)
    }
    default: {
      const first = Object.values(input).find(v => typeof v === 'string')
      return makeHead(tool, mcpName(tool), first ? clip(first, 60) : '')
    }
  }
}

/** A tool row as parts the renderer colours: verb, target, line counts, a short tail, the file 👁 opens. */
export type Row = Head & { added?: number; removed?: number; tail: string; focus?: string }

const editRow = (tool: string, input: Input, output: unknown, cwd: string): Row => {
  const target = folderFile(relTo(cwd, String(input.file_path ?? input.notebook_path ?? '')))
  const c = output && typeof output === 'object' ? changeOf(tool, output as Input, cwd, input) : undefined
  if (!c) {
    return { ...makeHead(tool, tool === ToolName.Write ? 'Write' : 'Update', target), tail: '' }
  }
  return c.kind === ChangeKind.Create
    ? { ...makeHead(tool, 'Create', target), added: c.added, tail: '', focus: c.path }
    : { ...makeHead(tool, 'Update', target), added: c.added, removed: c.removed, tail: '', focus: c.path }
}

const readResult = (out: Input): string => {
  const file = out.file
  if (out.type !== 'text' || !file) {
    return out.type ? String(out.type) : ''
  }
  const total = Number(file.totalLines ?? file.numLines ?? 0)
  const shown = Number(file.numLines ?? total)
  const start = Number(file.startLine ?? 1)
  return shown < total ? `L${start}-${start + shown - 1} of ${total}` : plural(total, 'line')
}

const bashResult = (out: Input): string => {
  const git = gitEventsOf(out)
  if (git.length) {
    return git.join(', ')
  }
  if (out.hiddenRunFailure) {
    return out.hiddenRunFailure === 'tests' ? 'tests failed' : 'reported a failure'
  }
  if (out.backgroundTaskId) {
    return out.timedOutAfterMs ? `moved to background after ${durationOf(out.timedOutAfterMs)}` : 'in background'
  }
  if (out.interrupted) {
    return 'interrupted'
  }
  const lines = meaningfulLines(String(out.stdout ?? '') + '\n' + String(out.stderr ?? ''))
  return lines.length === 0 ? 'no output' : plural(lines.length, 'line')
}

const grepResult = (out: Input): string => {
  const files = Number(out.numFiles ?? 0)
  if (out.mode === 'content') {
    const lines = Number(out.numLines ?? 0)
    return lines === 0 ? 'no matches' : `${plural(lines, 'line')}${files ? ' in ' + plural(files, 'file') : ''}`
  }
  if (out.mode === 'count') {
    const matches = Number(out.numMatches ?? 0)
    return matches === 0 ? 'no matches' : plural(matches, 'match', 'matches')
  }
  return files === 0 ? 'no matches' : plural(files, 'file')
}

/** A short tail for a successful call (`143 lines`, `no matches`, `PR #12 created`); empty when there is nothing worth adding. */
export const resultOf = (tool: string, output: unknown): string => {
  if (!output || typeof output !== 'object') {
    return ''
  }
  const out = output as Input
  switch (tool) {
    case ToolName.Read:
      return readResult(out)
    case ToolName.Bash:
      return bashResult(out)
    case ToolName.Grep:
      return grepResult(out)
    case ToolName.Glob: {
      const n = Number(out.numFiles ?? out.filenames?.length ?? 0)
      return n === 0 ? 'no files' : plural(n, 'file') + (out.truncated ? '+' : '')
    }
    case ToolName.WebFetch:
      return out.code ? `${out.code}, ${sizeOf(Number(out.bytes ?? 0))}` : ''
    case ToolName.Agent:
    case ToolName.Task:
      return typeof out.totalToolUseCount === 'number'
        ? `${plural(out.totalToolUseCount, 'tool')}, ${durationOf(Number(out.totalDurationMs ?? 0))}`
        : ''
    case ToolName.ToolSearch:
      return Array.isArray(out.matches) ? plural(out.matches.length, 'tool') : ''
    case ToolName.AskUserQuestion: {
      const answers = Object.values((out.answers ?? {}) as Record<string, string>).filter(Boolean)
      return clip(answers.length ? answers.join('; ') : out.response, TARGET_CHARS)
    }
    default:
      return ''
  }
}

/** The text a failed call reported, cut to its exit code and the line that says why. */
export const errorOf = (output: unknown): string => {
  const text = typeof output === 'string' ? output : String((output as Input)?.stderr ?? (output as Input)?.error ?? '')
  const lines = meaningfulLines(text)
  const exit = lines.map(l => /^Exit code (\d+)/i.exec(l)?.[1]).find(Boolean)
  const reason = lines.filter(l => !/^Exit code \d+/i.test(l)).at(-1)
  return [exit && `exit ${exit}`, reason && clip(reason, 80)].filter(Boolean).join(' · ')
}

export const outcomeOf = (call: Call): Outcome => {
  if (call.isRunning) {
    return Outcome.Running
  }
  if (call.isErrored || call.isInterrupted) {
    return Outcome.Failed
  }
  const out = call.output as Input | undefined
  return call.tool === ToolName.Bash && out?.hiddenRunFailure ? Outcome.Warn : Outcome.Ok
}

export const GLYPH: Record<Outcome, string> = {
  [Outcome.Running]: '…',
  [Outcome.Ok]: '✓',
  [Outcome.Warn]: '!',
  [Outcome.Failed]: '✗',
}

/** A tool call as coloured parts: what it did and how it went, not what it printed. */
export const rowOf = (call: Call, cwd: string): Row => {
  const input = inputOf(call.input)
  if (isEditTool(call.tool)) {
    if (call.isInterrupted || call.isErrored) {
      return { ...editRow(call.tool, input, undefined, cwd), tail: call.isInterrupted ? 'interrupted' : errorOf(call.output) }
    }
    return editRow(call.tool, input, call.output, cwd)
  }
  const base = headOf(call.tool, input, cwd)
  if (call.isInterrupted) {
    return { ...base, tail: 'interrupted' }
  }
  const out = call.output as Input | undefined
  const changed = call.tool === ToolName.Bash && !call.isErrored && out && typeof out === 'object' ? bashChanges(out, cwd) : []
  const focus = changed.find(f => f.kind !== ChangeKind.Delete)?.path
  const tail = call.isErrored ? errorOf(call.output) : call.isRunning ? '' : resultOf(call.tool, call.output)
  return { ...base, tail, focus }
}

const countsText = (row: Pick<Row, 'added' | 'removed'>): string =>
  row.added === undefined ? '' : ` +${row.added}${row.removed === undefined ? '' : `/-${row.removed}`}`

/** A row as plain text, as the renderer lays it out. */
export const rowText = (row: Row): string =>
  `${row.verb}${row.target ? '  ' + row.target : ''}${countsText(row)}${row.tail ? ' · ' + row.tail : ''}`

/** One line for a tool call. */
export const rowLine = (call: Call, cwd: string): string => rowText(rowOf(call, cwd))

/** The short target a group line names for one call: a file name, a pattern, a description. */
const targetOf = (call: Call): string => {
  const input = inputOf(call.input)
  switch (call.tool) {
    case ToolName.Read:
      return baseName(input.file_path)
    case ToolName.Grep:
    case ToolName.Glob:
      return clip(input.pattern, GROUP_TARGET_CHARS)
    case ToolName.Bash:
      return clip(input.description ?? input.command, GROUP_TARGET_CHARS)
    case ToolName.Repl:
      return clip(input.description ?? input.code, GROUP_TARGET_CHARS)
    default:
      return clip(Object.values(input).find(v => typeof v === 'string'), GROUP_TARGET_CHARS)
  }
}

const VERB: Record<string, string> = { [ToolName.Bash]: 'Ran', [ToolName.Repl]: 'Ran' }

/** One tool's share of a group line. */
export type GroupPart = { verb: string; tone: Tone; targets: string }

/** A run of calls grouped by tool in first-use order, each naming what it touched. */
export const groupParts = (calls: readonly Call[]): GroupPart[] =>
  [...new Set(calls.map(c => c.tool))].map(tool => {
    const targets = [...new Set(calls.filter(c => c.tool === tool).map(targetOf).filter(Boolean))]
    const more = targets.length > GROUP_TARGETS ? ` +${targets.length - GROUP_TARGETS}` : ''
    return {
      verb: VERB[tool] ?? mcpName(tool),
      tone: toneOf(tool),
      targets: targets.slice(0, GROUP_TARGETS).join(', ') + more,
    }
  })

/** A run of calls as one line: `Read a.ts, b.ts +3 · Grep TODO`. */
export const groupLine = (calls: readonly Call[]): string =>
  groupParts(calls).map(p => `${p.verb} ${p.targets}`.trim()).join(' · ')

/** The group's outcome: running if any call runs, failed if any failed, warn if any warned. */
export const groupOutcome = (calls: readonly Call[]): Outcome => {
  const all = calls.map(outcomeOf)
  return [Outcome.Running, Outcome.Failed, Outcome.Warn].find(o => all.includes(o)) ?? Outcome.Ok
}

const INNER_CALL_RE = /\btools\.(?:mcp__\w+|[A-Z]\w*)\s*\(/
/** One-line quoted strings and comments, found in a single pass so a stray quote inside a comment pairs with nothing. */
const STRING_OR_COMMENT_RE = /'(?:[^'\\\n]|\\.)*'|"(?:[^"\\\n]|\\.)*"|\/\/[^\n]*|\/\*[\s\S]*?\*\//g
/** Work a script does itself, with no tool row to show for it: a shell via `$`, or the file helpers. */
const OWN_WORK_RE = /\$\s*[`(.]|\b(?:file|write|edit)\s*\(|\btools\.(?:Bash|Monitor)\s*\(/

/** The code with strings and comments emptied, so a word inside data or a comment is not read as a call. */
const codeOnly = (code: string): string => code.replace(STRING_OR_COMMENT_RE, m => (m.startsWith('/') ? ' ' : "''"))

/**
 * A REPL call whose work is the tool calls it makes (`tools.AskUserQuestion`, `tools.mcp__x__y`, `tools.Skill`): each
 * draws its own row, so the Run row above them says nothing more. Scripts that also run a shell or touch files keep it.
 */
export const isToolWrapper = (call: Call): boolean => {
  if (call.tool !== ToolName.Repl) return false
  const code = codeOnly(String(inputOf(call.input).code ?? ''))
  return INNER_CALL_RE.test(code) && !OWN_WORK_RE.test(code)
}

/** A `Poll` that came back empty: no output, or only the "(no pending events)" line. One that delivered an event (a script's result, a notification) is how the user sees that output. */
const isEmptyPoll = (call: Call): boolean => {
  const out = call.output
  const text = typeof out === 'string' ? out : out === undefined || out === null ? '' : JSON.stringify(out)
  const rest = text.replace(/\(no pending events\)/g, '').trim()
  return rest === '' || rest === '""'
}

/** A row worth no line of its own when it went well: an empty Code Mode `Poll`, and a REPL call that only calls tools (not a shell), which draw their own rows. */
export const isQuiet = (call: Call): boolean =>
  ((call.tool === ToolName.Poll && isEmptyPoll(call)) || isToolWrapper(call)) && outcomeOf(call) === Outcome.Ok

/** The calls of a group that draw: not quiet, and not of a past turn. Judged one by one, since a group can run on past a turn boundary. */
export const visibleCalls = <T>(calls: readonly T[], isPast: readonly boolean[], isQuietCall: (call: T) => boolean): T[] =>
  calls.filter((c, i) => !isPast[i] && !isQuietCall(c))

/** What makes two Read rows the same, or undefined for a row that never folds: anything but a finished, successful Read. The content counts, so a polled file whose text changed starts a new run. */
export const readFoldKey = (call: Call, row: Row): string | undefined => {
  if (call.tool !== ToolName.Read || outcomeOf(call) !== Outcome.Ok) {
    return undefined
  }
  const file = (call.output as Input | undefined)?.file as Input | undefined
  return `${rowText(row)}\n${String(file?.content ?? '')}`
}

/** Folds a run of identical Read rows into its first row. */
export type ReadFold = {
  /** True when this row repeats the Read row just before it (and so draws nothing). A row decides once, so a re-render never flips it. */
  isRepeat(id: string, key: string | undefined): boolean
  /** How many rows the run that starts at `id` holds, itself included. */
  countOf(id: string): number
  /** Ends the current run: a row that draws without asking `isRepeat` (a folded group) calls it. */
  breakRun(): void
}

type Run = { key: string; first: string }

export const createReadFold = (): ReadFold => {
  const decided = new Map<string, boolean>()
  const counts = new Map<string, number>()
  const current: { run: Run | undefined } = { run: undefined }

  return {
    isRepeat(id, key) {
      const known = decided.get(id)
      if (known !== undefined) {
        return known
      }
      const run = current.run
      const repeatsRun = key !== undefined && run !== undefined && run.key === key
      if (repeatsRun) {
        counts.set(run.first, (counts.get(run.first) ?? 1) + 1)
      } else {
        current.run = key === undefined ? undefined : { key, first: id }
      }
      decided.set(id, repeatsRun)
      return repeatsRun
    },
    countOf: id => counts.get(id) ?? 1,
    breakRun() {
      current.run = undefined
    },
  }
}

/** The tail of the first row of a folded run: `1 line ×56`. */
export const foldedTail = (tail: string, count: number): string => (count > 1 ? `${tail ? tail + ' ' : ''}×${count}` : tail)

/**
 * The row to draw for a tool call under the Read fold, or undefined when it repeats the Read just before it.
 * A running call and a call with no id are drawn as they are and decide nothing, so the finished draw decides.
 */
export const foldReadRow = (fold: ReadFold, id: string | undefined, call: Call, row: Row): Row | undefined => {
  if (id === undefined || outcomeOf(call) === Outcome.Running) {
    return row
  }
  if (fold.isRepeat(id, readFoldKey(call, row))) {
    return undefined
  }
  return { ...row, tail: foldedTail(row.tail, fold.countOf(id)) }
}

/** An empty count of the main loop's work in one turn. */
export const emptyTurn = (): Omit<TurnSummary, 'durationMs'> => ({ tools: 0, failed: 0, files: [], git: [], uses: {}, added: 0, removed: 0 })

const SECONDS_PER_MINUTE = 60
const SECONDS_PER_HOUR = 3600
/** A call quicker than this shows no time: `0:00` on every read is noise. */
const MIN_SHOWN_MS = 1000

const twoDigits = (n: number): string => String(n).padStart(2, '0')

/** A duration as a clock reads it: `0:42`, `2:31`, `1:02:03`. */
export const clockOf = (ms: number): string => {
  const total = Math.max(0, Math.round(ms / 1000))
  const hours = Math.floor(total / SECONDS_PER_HOUR)
  const minutes = Math.floor((total % SECONDS_PER_HOUR) / SECONDS_PER_MINUTE)
  const seconds = twoDigits(total % SECONDS_PER_MINUTE)
  return hours > 0 ? `${hours}:${twoDigits(minutes)}:${seconds}` : `${minutes}:${seconds}`
}

/** The time a row shows for a call, or '' when it is unknown or under a second. */
export const shownClock = (ms: number | undefined): string =>
  ms === undefined || ms < MIN_SHOWN_MS ? '' : clockOf(ms)

/** The tools a turn used, most used first, ties by name: `Read ×15, Bash ×10`. */
export const usesText = (uses: Readonly<Record<string, number>>): string =>
  [...Object.entries(uses)]
    .sort(([aName, a], [bName, b]) => b - a || aName.localeCompare(bName))
    .map(([tool, n]) => `${mcpName(tool)} ×${n}`)
    .join(', ')

/** One tool call counted into a turn's `uses`. */
export const countUse = (uses: Readonly<Record<string, number>> | undefined, tool: string): Record<string, number> => ({
  ...uses,
  [tool]: (uses?.[tool] ?? 0) + 1,
})

/** The `session.append` doors the mod reads. */
export const Door = { Prompt: 'prompt' } as const
export type Door = (typeof Door)[keyof typeof Door]

/**
 * Which main-loop turn each transcript row and tool call belongs to, numbered from 1.
 * A typed prompt opens the next turn. Typed while a turn runs, it waits for that turn to end, so the running turn stays current.
 */
export type TurnTracker = {
  /** Tags the prompt row with its turn; true when that moved the current turn on. */
  onPrompt(id: string): boolean
  /** True when the starting turn moved the current turn on. */
  onTurnStart(): boolean
  onTurnEnd(): void
  /** Tags a row or call with the current turn; a second tag of one id keeps the first. */
  tag(id: string): void
  turnOf(id: string): number | undefined
  current(): number
  /** Carries the count on after a reload, which keeps the current turn but forgets every tag; never lowers it. */
  resume(turnNumber: number): void
}

type TrackerState = { turn: number; pending: number | undefined; isRunning: boolean; rowsThisTurn: number }

export const createTurnTracker = (): TurnTracker => {
  const turns = new Map<string, number>()
  const state: TrackerState = { turn: 0, pending: undefined, isRunning: false, rowsThisTurn: 0 }

  return {
    onPrompt(id) {
      // The engine may start the turn before it appends the prompt that started it.
      if (state.isRunning && state.rowsThisTurn === 0 && state.pending === undefined) {
        turns.set(id, state.turn)
        state.rowsThisTurn += 1
        return false
      }
      const next = state.pending ?? state.turn + 1
      state.pending = next
      turns.set(id, next)
      if (state.isRunning || state.turn === next) {
        return false
      }
      state.turn = next
      return true
    },
    onTurnStart() {
      state.isRunning = true
      state.rowsThisTurn = 0
      const next = state.pending ?? state.turn + 1
      state.pending = undefined
      const moved = next !== state.turn
      state.turn = next
      return moved
    },
    onTurnEnd() {
      state.isRunning = false
    },
    tag(id) {
      if (!turns.has(id)) {
        turns.set(id, state.turn)
        state.rowsThisTurn += 1
      }
    },
    turnOf: id => turns.get(id),
    current: () => state.turn,
    resume(turnNumber) {
      state.turn = Math.max(state.turn, turnNumber)
    },
  }
}

/** True for a row of a turn before the current one, which draws collapsed; a row with no known turn draws in full. */
export const isPastTurn = (turnNumber: number | undefined, current: number): boolean =>
  turnNumber !== undefined && turnNumber < current

/** The lines a set of file changes added and removed. */
export const linesOf = (changes: readonly FileChange[]): { added: number; removed: number } => ({
  added: changes.reduce((n, c) => n + c.added, 0),
  removed: changes.reduce((n, c) => n + c.removed, 0),
})

/** One piece of a collapsed turn's line, which the renderer colours by kind. */
export const CollapsedKind = {
  Uses: 'uses',
  Added: 'added',
  Removed: 'removed',
  Failed: 'failed',
  Git: 'git',
  Clock: 'clock',
} as const
export type CollapsedKind = (typeof CollapsedKind)[keyof typeof CollapsedKind]

/** `sep` is drawn dim before `text`. */
export type CollapsedPart = { kind: CollapsedKind; sep: string; text: string }

/** A past turn's line in parts: what it used, its line counts, failures, git work, then its time. */
export const collapsedParts = (word: string, turn: TurnSummary): CollapsedPart[] => {
  const added = turn.added ?? 0
  const removed = turn.removed ?? 0
  const hasLines = added > 0 || removed > 0
  return [
    { kind: CollapsedKind.Uses, sep: '', text: usesText(turn.uses ?? {}) || word },
    ...(hasLines
      ? [
          { kind: CollapsedKind.Added, sep: ' ', text: `+${added}` },
          { kind: CollapsedKind.Removed, sep: '/', text: `-${removed}` },
        ]
      : []),
    ...(turn.failed > 0 ? [{ kind: CollapsedKind.Failed, sep: ' · ', text: `${turn.failed} failed` }] : []),
    ...turn.git.map(text => ({ kind: CollapsedKind.Git, sep: ' · ', text })),
    { kind: CollapsedKind.Clock, sep: ' ', text: clockOf(turn.durationMs) },
  ]
}

/** A collapsed turn as plain text: `Read ×15, Bash ×10 +10/-20 · committed 1a2b3c4 2:31`. */
export const collapsedText = (parts: readonly CollapsedPart[]): string => parts.map(p => p.sep + p.text).join('')

/** A past turn's prompt as its description: its first line that is not blank, clipped. */
export const describeTurn = (text: string): string => clip(text.trim(), TARGET_CHARS)

/** One piece of a turn's closing line, which the renderer colours by kind. */
export const TurnPartKind = { Duration: 'duration', Tools: 'tools', Failed: 'failed', Files: 'files', Git: 'git' } as const
export type TurnPartKind = (typeof TurnPartKind)[keyof typeof TurnPartKind]

export type TurnPart = { kind: TurnPartKind; text: string }

/** The turn's closing line in parts: `Baked for 1m 4s`, `12 tools`, `1 failed`, `3 files`, then each git event. */
export const turnParts = (word: string, turn: TurnSummary): TurnPart[] => [
  { kind: TurnPartKind.Duration, text: `${word} for ${durationOf(turn.durationMs)}` },
  ...(turn.tools > 0 ? [{ kind: TurnPartKind.Tools, text: plural(turn.tools, 'tool') }] : []),
  ...(turn.failed > 0 ? [{ kind: TurnPartKind.Failed, text: `${turn.failed} failed` }] : []),
  ...(turn.files.length > 0 ? [{ kind: TurnPartKind.Files, text: plural(turn.files.length, 'file') }] : []),
  ...turn.git.map(text => ({ kind: TurnPartKind.Git, text })),
]

/** turnParts joined with ` · `. */
export const turnLine = (word: string, turn: TurnSummary): string =>
  turnParts(word, turn).map(p => p.text).join(' · ')

/** What a unified diff pasted in a reply touches. */
export type FenceDiff = { files: string[]; added: number; removed: number }

const DIFF_LANGUAGES: ReadonlySet<string> = new Set(['diff', 'patch', 'udiff'])
const DIFF_HEAD_RE = /^(diff --git |--- |\+\+\+ |@@ )/m

/** True for a fence that holds a unified diff: tagged `diff`, or untagged and shaped like one. */
export const isDiffFence = (language: string, source: string): boolean =>
  DIFF_LANGUAGES.has(language) || (language === '' && DIFF_HEAD_RE.test(source) && /^@@ /m.test(source))

type DiffLine = { text: string; isHeader: boolean }

/** Marks the lines of each file's header: from its start or `diff --git` up to its first `@@`, where `---` and `+++` name files. */
const tagHeaders = (lines: readonly string[]): DiffLine[] =>
  lines.reduce<{ out: DiffLine[]; inHeader: boolean }>(
    (acc, text) => {
      const inHeader = text.startsWith('diff --git ') ? true : text.startsWith('@@') ? false : acc.inHeader
      return { out: [...acc.out, { text, isHeader: inHeader }], inHeader }
    },
    { out: [], inHeader: true },
  ).out

const diffPathOf = ({ text, isHeader }: DiffLine): string | undefined => {
  const git = /^diff --git a\/(\S+) b\/(\S+)/.exec(text)
  if (git) {
    return git[2]
  }
  const plus = isHeader ? /^\+\+\+ (?:b\/)?(\S+)/.exec(text) : null
  return plus && plus[1] !== '/dev/null' ? plus[1] : undefined
}

/** The files and line counts of a unified diff; header lines are not counted. */
export const parseFenceDiff = (source: string): FenceDiff => {
  const lines = tagHeaders(source.split('\n'))
  const body = lines.filter(l => !l.isHeader).map(l => l.text)
  return {
    files: [...new Set(lines.map(diffPathOf).filter((p): p is string => Boolean(p)))],
    added: body.filter(l => l.startsWith('+')).length,
    removed: body.filter(l => l.startsWith('-')).length,
  }
}

/** The changed files a pasted diff names, matched on the path from the repo root or its tail. */
export const changedIn = (diff: FenceDiff, changed: readonly FileChange[]): FileChange[] =>
  changed.filter(c => diff.files.some(f => c.rel === f || c.path.endsWith('/' + f)))

/** A pasted diff's file names and counts. */
export const fenceLine = (diff: FenceDiff): { names: string; text: string } => {
  const names = diff.files.map(baseName)
  const more = names.length > GROUP_TARGETS ? ` +${names.length - GROUP_TARGETS}` : ''
  const shown = (names.slice(0, GROUP_TARGETS).join(', ') || 'patch') + more
  return { names: shown, text: `Diff  ${shown} +${diff.added}/-${diff.removed}` }
}
