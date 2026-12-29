

/**
 * A tool's input or result as the engine hands it over: shapes vary by tool and build.
 * @typedef {Record<string, any>} Input
 *
 * @typedef {{ path: string, rel: string, kind: 'update' | 'create' | 'delete', added: number, removed: number }} FileChange
 *
 * What the main loop did in one turn, keyed by the duration its closing line shows.
 * `startedAt` keys its recorded start in overbridge's turn ring; `turnNumber` is the mod's turn tracker count.
 * @typedef {{ durationMs: number, startedAt?: number, tools: number, failed: number, files: string[], git: string[], turnNumber?: number, uses?: Record<string, number>, added?: number, removed?: number }} TurnSummary
 *
 * @typedef {{ content: string, activeForm: string, status: 'pending' | 'in_progress' | 'completed' }} Todo
 */

export const inputOf = (raw) => (raw ?? {})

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
}

export const ChangeKind = { Update: 'update', Create: 'create', Delete: 'delete' }

/** How a finished call went, for the row's glyph and colour. */
export const Outcome = { Running: 'running', Ok: 'ok', Warn: 'warn', Failed: 'failed' }

/** One tool call as a row or group sees it. */

const EDIT_TOOLS = new Set([ToolName.Edit, ToolName.Write, ToolName.MultiEdit, ToolName.NotebookEdit])
const PATH_MAX_CHARS = 60
const TARGET_CHARS = 70
const GROUP_TARGET_CHARS = 30
const GROUP_TARGETS = 2

export const isEditTool = (tool) => EDIT_TOOLS.has(tool)

export const clip = (s, n = 80) => {
  const line = String(s ?? '').split('\n')[0] .trim()
  return line.length > n ? line.slice(0, n - 1) + '…' : line
}

export const relTo = (cwd, path) =>
  cwd && path.startsWith(cwd + '/') ? path.slice(cwd.length + 1) : path

export const absOf = (cwd, path) =>
  path.startsWith('/') ? path : cwd + '/' + path

/** Cuts a path from the front, at a separator where it can, since the end names the file. */
export const truncatePath = (path, max = PATH_MAX_CHARS) => {
  if (path.length <= max) {
    return path
  }
  const tail = path.slice(-(max - 1))
  const sep = tail.indexOf('/')
  return '…' + (sep > 0 && sep < tail.length - 1 ? tail.slice(sep) : tail)
}

const shortPath = (cwd, path) => truncatePath(relTo(cwd, String(path ?? '')))

/** The folder and file name only (`hooks/summary.mjs`), which is enough to place a file. */
export const folderFile = (path) => path.split('/').filter(Boolean).slice(-2).join('/')

const baseName = (path) => String(path ?? '').split('/').filter(Boolean).at(-1) ?? ''

const ANSI_RE = /\x1b\[[0-9;?]*[ -/]*[@-~]/g
const REMINDER_RE = /<system-reminder>[\s\S]*?<\/system-reminder>/g
const TAG_RE = /<\/?tool_use_error>/g
const EXIT_CODE_RE = /^Exit code (\d+)/i

/** Tool output as a person reads it: no colour codes, injected reminders or error tags. */
export const cleanText = (text) =>
  text.replace(REMINDER_RE, '').replace(ANSI_RE, '').replace(TAG_RE, '').trim()

const meaningfulLines = (text) =>
  cleanText(text).split('\n').map(l => l.trim()).filter(Boolean)

const plural = (n, word, many = word + 's') => `${n} ${n === 1 ? word : many}`

const durationOf = (ms) => {
  const seconds = Math.round(ms / 1000)
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`
}

const sizeOf = (bytes) =>
  bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${Math.round(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`

const countPatch = (patch) => {
  const lines = Array.isArray(patch) ? patch.flatMap(h => (h?.lines ?? [])) : []
  return {
    added: lines.filter(l => l.startsWith('+')).length,
    removed: lines.filter(l => l.startsWith('-')).length,
  }
}

/** The change one finished Edit or Write made, from the tool's own result. */
export const changeOf = (tool, result, cwd, input) => {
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
export const bashChanges = (result, cwd) => {
  const diff = result?.bashEditDiff
  if (!diff || diff.unavailable || diff.skipped || !Array.isArray(diff.files)) {
    return []
  }
  const shown = (diff.files).map(f => {
    const path = absOf(cwd, String(f.filePath))
    const { added, removed } = countPatch(f.hunks)
    const kind = f.deleted ? ChangeKind.Delete : f.created ? ChangeKind.Create : ChangeKind.Update
    return { path, rel: relTo(cwd, path), kind, added, removed }
  })
  const known = new Set(shown.map(f => f.path))
  const created = new Set(((diff.createdFiles ?? [])).map(p => absOf(cwd, p)))
  const deleted = new Set(((diff.deletedFiles ?? [])).map(p => absOf(cwd, p)))
  const rest = ((diff.changedFiles ?? []))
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

/** Splits a shell command line into words, honouring quotes and backslash escapes. */
const words = (line) => {
  const out = []
  let cur = ''
  let quote = ''
  let isOpen = false

  for (let i = 0; i < line.length; i++) {
    const ch = line[i]

    if (quote) {
      if (ch === quote) quote = ''
      else if (ch === '\\' && quote === '"' && i + 1 < line.length) cur += line[++i]
      else cur += ch
    } else if (ch === '"' || ch === "'") {
      quote = ch
      isOpen = true
    } else if (ch === '\\' && i + 1 < line.length) {
      cur += line[++i]
      isOpen = true
    } else if (/\s/.test(ch)) {
      if (cur || isOpen) out.push(cur)
      cur = ''
      isOpen = false
    } else {
      cur += ch
      isOpen = true
    }
  }

  if (cur || isOpen) out.push(cur)

  return out
}

/** Paths a plain `rm` or `git rm` command removes (recursive forms and globs are skipped). */
const removedBy = (command, cwd) => {
  const out = []

  for (const part of command.split(/&&|;|\|\|/)) {
    const [first, ...rest] = words(part)
    const args = first === 'git' && rest[0] === 'rm' ? rest.slice(1) : first === 'rm' ? rest : undefined

    if (!args || args.some(a => /^-\w*[rR]/.test(a))) continue

    for (const tok of args)
      if (tok && !tok.startsWith('-') && !/[*?$`]/.test(tok)) out.push(absOf(cwd, tok))
  }

  return out
}

/** The files one successful call changed: an edit's own result, the engine's diff of a command, else what a plain `rm` names. */
export const changesOf = (tool, input, result, cwd) => {
  if (isEditTool(tool)) {
    const c = result ? changeOf(tool, result, cwd, input) : undefined
    return c ? [c] : []
  }
  if (tool !== ToolName.Bash || typeof input.command !== 'string') return []
  const fromDiff = result ? bashChanges(result, cwd) : []
  return fromDiff.length
    ? fromDiff
    : removedBy(input.command, cwd).map(path => ({ path, rel: relTo(cwd, path), kind: ChangeKind.Delete, added: 0, removed: 0 }))
}

/** git and gh work a Bash command did, in a few words each (`committed 1a2b3c4`, `PR #12 created`). */
export const gitEventsOf = (result) => {
  const op = result?.gitOperation
  if (!op) {
    return []
  }
  return [
    op.commit && `${op.commit.kind} ${String(op.commit.sha).slice(0, 7)}`,
    op.branch && `${op.branch.action} ${op.branch.ref}`,
    op.push && `pushed ${op.push.branch}`,
    op.pr && op.pr.changed !== false && `PR #${op.pr.number} ${op.pr.action}`,
  ].filter((s) => Boolean(s))
}

const mcpName = (tool) => tool.replace(/^mcp__.+?__/, '')

const toolSearchQuery = (query) =>
  query.startsWith('select:')
    ? query.slice('select:'.length).split(',').map(n => mcpName(n.trim())).filter(Boolean).join(', ')
    : query

/** What kind of work a row's verb names; the row tints the verb by it. */
export const Tone = { Look: 'look', Change: 'change', Run: 'run', Agent: 'agent', Meta: 'meta' }

/** The call's verb, its target and the kind of work. */

const TONE_OF = {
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

export const toneOf = (tool) => TONE_OF[tool] ?? Tone.Meta

const makeHead = (tool, verb, target) => ({ verb, target, tone: toneOf(tool) })

/** What the call is about: the tool's short name and its target. */
export const headOf = (tool, raw, cwd) => {
  const input = inputOf(raw)
  switch (tool) {
    case ToolName.Read:
      return makeHead(tool, 'Read', shortPath(cwd, input.file_path))
    case ToolName.Bash:
      return makeHead(tool, 'Bash', clip(input.description ?? input.command))
    case ToolName.Repl:
      return makeHead(tool, 'Run', clip(input.description ?? ''))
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
      const todos = (input.todos ?? [])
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

const editRow = (tool, input, output, cwd) => {
  const target = folderFile(relTo(cwd, String(input.file_path ?? input.notebook_path ?? '')))
  const c = output && typeof output === 'object' ? changeOf(tool, output, cwd, input) : undefined
  if (!c) {
    return { ...makeHead(tool, tool === ToolName.Write ? 'Write' : 'Update', target), tail: '' }
  }
  return c.kind === ChangeKind.Create
    ? { ...makeHead(tool, 'Create', target), added: c.added, tail: '', focus: c.path }
    : { ...makeHead(tool, 'Update', target), added: c.added, removed: c.removed, tail: '', focus: c.path }
}

const readResult = (out) => {
  const file = out.file
  if (out.type !== 'text' || !file) {
    return out.type ? String(out.type) : ''
  }
  const total = Number(file.totalLines ?? file.numLines ?? 0)
  const shown = Number(file.numLines ?? total)
  const start = Number(file.startLine ?? 1)
  return shown < total ? `L${start}-${start + shown - 1} of ${total}` : plural(total, 'line')
}

const bashResult = (out) => {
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

const grepResult = (out) => {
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
export const resultOf = (tool, output) => {
  if (!output || typeof output !== 'object') {
    return ''
  }
  const out = output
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
      const answers = Object.values((out.answers ?? {})).filter(Boolean)
      return clip(answers.length ? answers.join('; ') : out.response, TARGET_CHARS)
    }
    default:
      return ''
  }
}

/** The text a failed call reported, cut to its exit code and the line that says why: the last one, or the `first`. */
export const errorOf = (output, { first = false } = {}) => {
  const text = typeof output === 'string' ? output : String((output)?.stderr ?? (output)?.error ?? '')
  const lines = meaningfulLines(text.replace(/^Error: /, ''))
  const exit = lines.map(l => EXIT_CODE_RE.exec(l)?.[1]).find(Boolean)
  const reason = lines.filter(l => !EXIT_CODE_RE.test(l)).at(first ? 0 : -1)
  return [exit && `exit ${exit}`, reason && clip(reason, 80)].filter(Boolean).join(' · ')
}

export const outcomeOf = (call) => {
  if (call.isRunning) {
    return Outcome.Running
  }
  if (call.isErrored || call.isInterrupted) {
    return Outcome.Failed
  }
  const out = call.output
  return call.tool === ToolName.Bash && out?.hiddenRunFailure ? Outcome.Warn : Outcome.Ok
}

export const GLYPH = {
  [Outcome.Running]: '…',
  [Outcome.Ok]: '✓',
  [Outcome.Warn]: '!',
  [Outcome.Failed]: '✗',
}

/** A tool call as coloured parts: what it did and how it went, not what it printed. */
export const rowOf = (call, cwd) => {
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
  const out = call.output
  const changed = call.tool === ToolName.Bash && !call.isErrored && out && typeof out === 'object' ? bashChanges(out, cwd) : []
  const focus = changed.find(f => f.kind !== ChangeKind.Delete)?.path
  const tail = call.isErrored ? errorOf(call.output) : call.isRunning ? '' : resultOf(call.tool, call.output)
  return { ...base, tail, focus }
}

const countsText = (row) =>
  row.added === undefined ? '' : ` +${row.added}${row.removed === undefined ? '' : `/-${row.removed}`}`

/** A row as plain text, as the renderer lays it out. */
export const rowText = (row) =>
  `${row.verb}${row.target ? '  ' + row.target : ''}${countsText(row)}${row.tail ? ' · ' + row.tail : ''}`

/** One line for a tool call. */
export const rowLine = (call, cwd) => rowText(rowOf(call, cwd))

/** The short target a group line names for one call: a file name, a pattern, a description. */
const targetOf = (call) => {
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
      return clip(input.description ?? '', GROUP_TARGET_CHARS)
    default:
      return clip(Object.values(input).find(v => typeof v === 'string'), GROUP_TARGET_CHARS)
  }
}

const VERB = { [ToolName.Bash]: 'Ran', [ToolName.Repl]: 'Ran' }

/** One tool's share of a group line. */

/** A run of calls grouped by tool in first-use order, each naming what it touched. */
export const groupParts = (calls) =>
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
export const groupLine = (calls) =>
  groupParts(calls).map(p => `${p.verb} ${p.targets}`.trim()).join(' · ')

/** The group's outcome: running if any call runs, failed if any failed, warn if any warned. */
export const groupOutcome = (calls) => {
  const all = calls.map(outcomeOf)
  return [Outcome.Running, Outcome.Failed, Outcome.Warn].find(o => all.includes(o)) ?? Outcome.Ok
}

const INNER_CALL_RE = /\btools\.(?:mcp__\w+|[A-Z]\w*)\s*\(/
/** One-line quoted strings and comments, found in a single pass so a stray quote inside a comment pairs with nothing. */
const STRING_OR_COMMENT_RE = /'(?:[^'\\\n]|\\.)*'|"(?:[^"\\\n]|\\.)*"|\/\/[^\n]*|\/\*[\s\S]*?\*\//g
/** Work a script does itself, with no tool row to show for it: a shell via `$`, or the file helpers. */
const OWN_WORK_RE = /\$\s*[`(.]|\b(?:file|write|edit)\s*\(|\btools\.(?:Bash|Monitor)\s*\(/

/** The code with strings and comments emptied, so a word inside data or a comment is not read as a call. */
const codeOnly = (code) => code.replace(STRING_OR_COMMENT_RE, m => (m.startsWith('/') ? ' ' : "''"))

/**
 * A REPL call whose work is the tool calls it makes (`tools.AskUserQuestion`, `tools.mcp__x__y`, `tools.Skill`): each
 * draws its own row, so the Run row above them says nothing more. Scripts that also run a shell or touch files keep it.
 */
export const isToolWrapper = (call) => {
  if (call.tool !== ToolName.Repl) return false
  const code = codeOnly(String(inputOf(call.input).code ?? ''))
  return INNER_CALL_RE.test(code) && !OWN_WORK_RE.test(code)
}

/** A `Poll` that came back empty: no output, or only the "(no pending events)" line. One that delivered an event (a script's result, a notification) is how the user sees that output. */
const isEmptyPoll = (call) => {
  const out = call.output
  const text = typeof out === 'string' ? out : out === undefined || out === null ? '' : JSON.stringify(out)
  const rest = text.replaceAll('(no pending events)', '').trim()
  return rest === '' || rest === '""'
}

/** A row worth no line of its own when it went well: an empty Code Mode `Poll`, and a REPL call that only calls tools (not a shell), which draw their own rows. */
export const isQuiet = (call) =>
  ((call.tool === ToolName.Poll && isEmptyPoll(call)) || isToolWrapper(call)) && outcomeOf(call) === Outcome.Ok

/** The calls of a group that draw: not quiet, and not of a past turn. Judged one by one, since a group can run on past a turn boundary. */
export const visibleCalls =(calls, isPast, isQuietCall) =>
  calls.filter((c, i) => !isPast[i] && !isQuietCall(c))

/** What makes two Read rows the same, or undefined for a row that never folds: anything but a finished, successful Read. The content counts, so a polled file whose text changed starts a new run. */
export const readFoldKey = (call, row) => {
  if (call.tool !== ToolName.Read || outcomeOf(call) !== Outcome.Ok) {
    return undefined
  }
  const file = (call.output)?.file
  return `${rowText(row)}\n${String(file?.content ?? '')}`
}

/** Folds a run of identical Read rows into its first row. */

export const createReadFold = () => {
  const decided = new Map()
  const counts = new Map()
  const current = { run: undefined }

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
export const foldedTail = (tail, count) => (count > 1 ? `${tail ? tail + ' ' : ''}×${count}` : tail)

/**
 * The row to draw for a tool call under the Read fold, or undefined when it repeats the Read just before it.
 * A running call and a call with no id are drawn as they are and decide nothing, so the finished draw decides.
 */
export const foldReadRow = (fold, id, call, row) => {
  if (id === undefined || outcomeOf(call) === Outcome.Running) {
    return row
  }
  if (fold.isRepeat(id, readFoldKey(call, row))) {
    return undefined
  }
  return { ...row, tail: foldedTail(row.tail, fold.countOf(id)) }
}

export const emptyTurn = () => ({ tools: 0, failed: 0, files: [], git: [], uses: {}, added: 0, removed: 0 })

const SECONDS_PER_MINUTE = 60
const SECONDS_PER_HOUR = 3600
/** A call quicker than this shows no time: `0:00` on every read is noise. */
const MIN_SHOWN_MS = 1000

const twoDigits = (n) => String(n).padStart(2, '0')

/** A duration as a clock reads it: `0:42`, `2:31`, `1:02:03`. */
export const clockOf = (ms) => {
  const total = Math.max(0, Math.round(ms / 1000))
  const hours = Math.floor(total / SECONDS_PER_HOUR)
  const minutes = Math.floor((total % SECONDS_PER_HOUR) / SECONDS_PER_MINUTE)
  const seconds = twoDigits(total % SECONDS_PER_MINUTE)
  return hours > 0 ? `${hours}:${twoDigits(minutes)}:${seconds}` : `${minutes}:${seconds}`
}

/** The time a row shows for a call, or '' when it is unknown or under a second. */
export const shownClock = (ms) =>
  ms === undefined || ms < MIN_SHOWN_MS ? '' : clockOf(ms)

/** The tools a turn used, most used first, ties by name: `Read ×15, Bash ×10`. */
export const usesText = (uses) =>
  [...Object.entries(uses)]
    .sort(([aName, a], [bName, b]) => b - a || aName.localeCompare(bName))
    .map(([tool, n]) => `${mcpName(tool)} ×${n}`)
    .join(', ')

export const countUse = (uses, tool) => ({
  ...uses,
  [tool]: (uses?.[tool] ?? 0) + 1,
})

/** The `session.append` doors the mod reads. */
export const Door = { Prompt: 'prompt' }

/**
 * Which main-loop turn each transcript row and tool call belongs to, numbered from 1.
 * A typed prompt opens the next turn. Typed while a turn runs, it waits for that turn to end, so the running turn stays current.
 */

export const createTurnTracker = () => {
  const turns = new Map()
  const state = { turn: 0, pending: undefined, isRunning: false, rowsThisTurn: 0 }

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
export const isPastTurn = (turnNumber, current) =>
  turnNumber !== undefined && turnNumber < current

/** The lines a set of file changes added and removed. */
export const linesOf = (changes) => ({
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
}

/** `sep` is drawn dim before `text`. */

/** A past turn's line in parts: what it used, its line counts, failures, git work, then its time. */
export const collapsedParts = (word, turn) => {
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
export const collapsedText = (parts) => parts.map(p => p.sep + p.text).join('')

/** A past turn's prompt as its description: its first line that is not blank, clipped. */
export const describeTurn = (text) => clip(text.trim(), TARGET_CHARS)

/** One piece of a turn's closing line, which the renderer colours by kind. */
export const TurnPartKind = { Duration: 'duration', Tools: 'tools', Failed: 'failed', Files: 'files', Git: 'git' }

/** The turn's closing line in parts: `Baked for 1m 4s`, `12 tools`, `1 failed`, `3 files`, then each git event. */
export const turnParts = (word, turn) => [
  { kind: TurnPartKind.Duration, text: `${word} for ${durationOf(turn.durationMs)}` },
  ...(turn.tools > 0 ? [{ kind: TurnPartKind.Tools, text: plural(turn.tools, 'tool') }] : []),
  ...(turn.failed > 0 ? [{ kind: TurnPartKind.Failed, text: `${turn.failed} failed` }] : []),
  ...(turn.files.length > 0 ? [{ kind: TurnPartKind.Files, text: plural(turn.files.length, 'file') }] : []),
  ...turn.git.map(text => ({ kind: TurnPartKind.Git, text })),
]

export const turnLine = (word, turn) =>
  turnParts(word, turn).map(p => p.text).join(' · ')

/** What a unified diff pasted in a reply touches. */

const DIFF_LANGUAGES = new Set(['diff', 'patch', 'udiff'])
const DIFF_HEAD_RE = /^(diff --git |--- |\+\+\+ |@@ )/m

/** True for a fence that holds a unified diff: tagged `diff`, or untagged and shaped like one. */
export const isDiffFence = (language, source) =>
  DIFF_LANGUAGES.has(language) || (language === '' && DIFF_HEAD_RE.test(source) && /^@@ /m.test(source))

/** Marks the lines of each file's header: from its start or `diff --git` up to its first `@@`, where `---` and `+++` name files. */
const tagHeaders = (lines) =>
  lines.reduce(
    (acc, text) => {
      const inHeader = text.startsWith('diff --git ') ? true : text.startsWith('@@') ? false : acc.inHeader
      return { out: [...acc.out, { text, isHeader: inHeader }], inHeader }
    },
    { out: [], inHeader: true },
  ).out

const diffPathOf = ({ text, isHeader }) => {
  const git = /^diff --git a\/(\S+) b\/(\S+)/.exec(text)
  if (git) {
    return git[2]
  }
  const plus = isHeader ? /^\+\+\+ (?:b\/)?(\S+)/.exec(text) : null
  return plus && plus[1] !== '/dev/null' ? plus[1] : undefined
}

/** The files and line counts of a unified diff; header lines are not counted. */
export const parseFenceDiff = (source) => {
  const lines = tagHeaders(source.split('\n'))
  const body = lines.filter(l => !l.isHeader).map(l => l.text)
  return {
    files: [...new Set(lines.map(diffPathOf).filter((p) => Boolean(p)))],
    added: body.filter(l => l.startsWith('+')).length,
    removed: body.filter(l => l.startsWith('-')).length,
  }
}

/** The changed files a pasted diff names, matched on the path from the repo root or its tail. */
export const changedIn = (diff, changed) =>
  changed.filter(c => diff.files.some(f => c.rel === f || c.path.endsWith('/' + f)))

/** A pasted diff's file names and counts. */
export const fenceLine = (diff) => {
  const names = diff.files.map(baseName)
  const more = names.length > GROUP_TARGETS ? ` +${names.length - GROUP_TARGETS}` : ''
  const shown = (names.slice(0, GROUP_TARGETS).join(', ') || 'patch') + more
  return { names: shown, text: `Diff  ${shown} +${diff.added}/-${diff.removed}` }
}
