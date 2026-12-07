import { atom, memberOf, read, update } from 'claude-code'
import type { Register } from 'claude-code'

import type { FileChange, Todo } from '../types'
import {
  absOf,
  bashChanges,
  type Call,
  ChangeKind,
  changedIn,
  changeOf,
  clip,
  collapsedTurn,
  countUse,
  createReadFold,
  createTurnTracker,
  describeTurn,
  emptyTurn,
  fenceLine,
  foldReadRow,
  GLYPH,
  gitEventsOf,
  groupOutcome,
  groupParts,
  isDiffFence,
  isEditTool,
  isPastTurn,
  isQuiet,
  Outcome,
  outcomeOf,
  parseFenceDiff,
  relTo,
  type Input,
  type Row,
  rowOf,
  shownClock,
  Tone,
  toneOf,
  ToolName,
  TurnPartKind,
  turnParts,
} from './summary'

const files = atom({ plugin: 'compact-work', key: 'files' } as const, [], {
  shape: 'files-1',
})
const todos = atom({ plugin: 'compact-work', key: 'todos' } as const, [], {
  shape: 'todos-1',
})
const turn = atom({ plugin: 'compact-work', key: 'turn' } as const, emptyTurn(), {
  shape: 'turn-1',
})
const turns = atom({ plugin: 'compact-work', key: 'turns' } as const, [], {
  shape: 'turns-1',
})

const current = atom({ plugin: 'compact-work', key: 'current' } as const, 0, {
  shape: 'current-1',
})
/** One member per tool_use_id (`memberOf`), so a row redraws when its own time lands and no other. */
const callMs = atom({ plugin: 'compact-work', key: 'callMs' } as const, 0, {
  shape: 'callMs-1',
})

const MAX_TURNS = 200

/**
 * Which turn each row and call belongs to. Rows of a turn before the current one collapse: the prompt to one line,
 * the closing line to what the turn used, everything between to nothing. The tags live in the module, so after a
 * reload the rows drawn before it show in full.
 */
const tracker = createTurnTracker()

type State$ = Parameters<typeof read>[0]

/** True when the row or call `id` belongs to a past turn. Reads `current`, so the row redraws as the turn moves on. */
const isPastRow = async ($: State$, id: string | undefined): Promise<boolean> => {
  const turnOfRow = id === undefined ? undefined : tracker.turnOf(id)
  return turnOfRow !== undefined && isPastTurn(turnOfRow, await read($, current))
}

const timeOf = async ($: State$, id: string | undefined): Promise<number | undefined> => {
  if (id === undefined) {
    return undefined
  }
  const ms = await read($, memberOf(callMs, { requestId: id }))
  return ms > 0 ? ms : undefined
}

/**
 * Collapses repeat updates of one file within a request into the row of the first. Rows decide once, on first render,
 * and keep that answer, so a re-render never flips a row. The first row is not redrawn when a later edit lands, so its
 * counts are read from the `files` atom each time it does render.
 */
const firstUpdate = new Map<string, string>()
const hiddenRows = new Map<string, boolean>()
const updatesOf = new Map<string, number>()

const resetUpdates = (): void => {
  firstUpdate.clear()
  updatesOf.clear()
}

/** True when this Update row repeats an earlier one to the same file (and so draws nothing); counts it otherwise. */
const isRepeatUpdate = (id: string | undefined, path: string): boolean => {
  if (!id) return false
  const known = hiddenRows.get(id)
  if (known !== undefined) return known
  const first = firstUpdate.get(path)
  const isRepeat = first !== undefined && first !== id
  if (!isRepeat) firstUpdate.set(path, id)
  hiddenRows.set(id, isRepeat)
  updatesOf.set(path, (updatesOf.get(path) ?? 0) + 1)
  return isRepeat
}
/** Consecutive identical Read rows (polling one output file, say) fold into the first, which shows ×N. Like updates, the first row picks up the count when it next renders. Counts outlive a request, so a redraw of an older run still shows them. */
const readFold = createReadFold()

const EYE = '👁'

const INSTRUCTION = [
  'Use TodoWrite for any task of 3+ steps; name each step by what it does ("Adding a button to x/y", "Implementing AC D: Eat Pasta").',
  'Do not paste diffs into your replies; the diff column shows the files you changed.',
  'Before each tool call, or each batch of calls made together, write one short line saying why you are making it (the goal it serves, not the command). The row under it shows what.',
].join(' ')

/** Theme keys, so the colours follow the person's theme. */
const GLYPH_COLOR: Record<Outcome, string> = {
  [Outcome.Running]: 'claude',
  [Outcome.Ok]: 'success',
  [Outcome.Warn]: 'warning',
  [Outcome.Failed]: 'error',
}

const TONE_COLOR: Record<Tone, string> = {
  [Tone.Look]: 'suggestion',
  [Tone.Change]: 'claude',
  [Tone.Run]: 'bashBorder',
  [Tone.Agent]: 'planMode',
  [Tone.Meta]: 'permission',
}

/** Times (a call's, a turn's) are drawn in the theme's grey. */
const GREY = 'inactive'

const PART_COLOR: Record<TurnPartKind, string | undefined> = {
  [TurnPartKind.Duration]: GREY,
  [TurnPartKind.Tools]: 'suggestion',
  [TurnPartKind.Failed]: 'error',
  [TurnPartKind.Files]: 'claude',
  [TurnPartKind.Git]: 'merged',
}

const TAIL_COLOR: Partial<Record<Outcome, string>> = {
  [Outcome.Warn]: 'warning',
  [Outcome.Failed]: 'error',
}

/** Splits a shell command line into words, honouring quotes and backslash escapes. */
const words = (line: string): string[] => {
  const out: string[] = []
  let cur = ''
  let quote = ''
  let isOpen = false

  for (let i = 0; i < line.length; i++) {
    const ch = line[i]!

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
const removedBy = (command: string, cwd: string): string[] => {
  const out: string[] = []

  for (const part of command.split(/&&|;|\|\|/)) {
    const [first, ...rest] = words(part)
    const args = first === 'git' && rest[0] === 'rm' ? rest.slice(1) : first === 'rm' ? rest : undefined

    if (!args || args.some(a => /^-\w*[rR]/.test(a))) continue

    for (const tok of args)
      if (tok && !tok.startsWith('-') && !/[*?$`]/.test(tok)) out.push(absOf(cwd, tok))
  }

  return out
}

const merge = (list: FileChange[], c: FileChange): FileChange[] => {
  const prev = list.find(f => f.path === c.path)
  const rest = list.filter(f => f.path !== c.path)
  if (!prev || c.kind === ChangeKind.Delete) return [...rest, c]
  return [
    ...rest,
    {
      ...c,
      kind: prev.kind === ChangeKind.Create ? ChangeKind.Create : c.kind,
      added: prev.added + c.added,
      removed: prev.removed + c.removed,
    },
  ]
}

/** Opens (or, pressed again, closes) overbridge's targeted diff panel: one edit's hunk, or one turn's change set. A failure is not the agent's concern. */
const toggleDiffPanel = ($: { process: { run(argv: string[]): Promise<unknown> } }, args: string[]): void =>
  void $.process.run(['overbridge', 'diff-panel', 'toggle', ...args]).catch(() => undefined)

/** The first turn a tool call was seen in, so a button on an older row opens the turn that call belonged to. */
const turnOf = new Map<string, number>()

const turnArgs = (startedAt: number | undefined): string[] => (startedAt === undefined ? [] : ['--turn-at', String(startedAt)])

/** What 👁 on a row that changed `path` opens: that call's edit, falling back to the file in the turn it ran in. */
const editArgs = (id: string, path: string, startedAt: number | undefined): string[] => {
  if (startedAt !== undefined && !turnOf.has(id)) turnOf.set(id, startedAt)
  return ['--edit', id, '--path', path, ...turnArgs(turnOf.get(id))]
}

/** Tells overbridge's diff viewer a file changed: it re-reads git and jumps there. A failure is not the agent's concern. */
const focusDiff = ($: { process: { run(argv: string[]): Promise<unknown> } }, path: string): void =>
  void $.process.run(['overbridge', 'diff-focus', path]).catch(() => undefined)

const cwdOf = async ($: { session: { cwd(): Promise<string> } }): Promise<string> => {
  try {
    return await $.session.cwd()
  } catch {
    return ''
  }
}

/** Tool rows sit this far in, so they read as belonging to the message above. */
const INDENT = '  '

type Ui = { ui: { resolve(e: any): any } }

/** Opens `path` in the editor or on GitHub, as the links in replies do. */
const openFile = ($: { process: { run(argv: string[]): Promise<unknown> } }, path: string, via: 'editor' | 'web'): void =>
  void $.process.run(['overbridge', 'open-file', `--${via}`, path]).catch(() => undefined)

/** One row as parts, with the buttons for the file it changed. */
const rowView = ($: any, e: any, row: Row, state: Outcome, key: string, callId: string, startedAt: number | undefined, ms: number | undefined) => {
  const { Box, Button, Text } = ($ as Ui).ui.resolve(e)
  const focus = row.focus
  const clock = state === Outcome.Running ? '' : shownClock(ms)

  return (
    <Box>
      <Text>
        <Text>{INDENT}</Text>
        <Text color={GLYPH_COLOR[state]}>{GLYPH[state]} </Text>
        <Text color={TONE_COLOR[row.tone]} bold>{row.verb}</Text>
        {row.target ? <Text>  {row.target}</Text> : null}
        {row.added !== undefined ? <Text color="success"> +{row.added}</Text> : null}
        {row.removed !== undefined ? <Text color="error">/-{row.removed}</Text> : null}
        {row.tail ? <Text color={TAIL_COLOR[state]} dimColor={!TAIL_COLOR[state]}> · {row.tail}</Text> : null}
        {clock ? <Text color={GREY}> - {clock}</Text> : null}
        {focus ? <Text> </Text> : null}
      </Text>
      {focus ? <Button key={`eye:${key}`} plain label={EYE} dimColor onPress={() => toggleDiffPanel($, editArgs(callId, focus, startedAt))} /> : null}
      {focus ? <Button key={`edit:${key}`} plain label=" ✎" dimColor onPress={() => openFile($, focus, 'editor')} /> : null}
      {focus ? <Button key={`web:${key}`} plain label=" ↗" dimColor onPress={() => openFile($, focus, 'web')} /> : null}
    </Box>
  )
}

export const register: Register = on => {
  on('prompt.compose', async ($, e, next) => {
    const out = await next(e)
    return {
      sections: [
        ...out.sections,
        { id: 'compact-work:instruction', text: INSTRUCTION, scope: 'session' as const },
      ],
    }
  })

  // A reload forgets the tags but not the turn count, so new rows still land in a turn after the collapsed ones.
  on('session.start', async ($, e, next) => {
    tracker.resume(await read($, current))
    return next(e)
  })

  // Each main-loop row is tagged with its turn; a typed prompt opens the next turn, which collapses the one before.
  on('session.append', async ($, e, next) => {
    if (e.agentId === undefined) {
      if (e.door === 'prompt') {
        if (tracker.onPrompt(e.uuid)) {
          await update($, current, () => tracker.current())
        }
      } else {
        tracker.tag(e.uuid)
      }
    }
    return next(e)
  })

  // A new request starts a new file list; the plan stays.
  on('prompt.submit', async ($, e, next) => {
    await update($, files, () => [])
    resetUpdates()
    readFold.breakRun()
    return next(e)
  })

  // Each main-loop turn counts its own work; the closing line reads it back by duration.
  on('turn.start', async ($, e, next) => {
    if (e.agentId === undefined) {
      if (tracker.onTurnStart()) {
        await update($, current, () => tracker.current())
      }
      await update($, turn, () => ({ ...emptyTurn(), startedAt: Date.now(), seq: tracker.current() }))
    }
    return next(e)
  })

  on('turn.complete', async ($, e, next) => {
    if (e.agentId === undefined) {
      if (e.isAborted) {
        await update($, todos, () => [])
      }
      const done = { ...(await read($, turn)), durationMs: e.durationMs }
      await update($, turns, list => [...list, done].slice(-MAX_TURNS))
    }
    return next(e)
  })

  on('tool.call', async ($, e, next) => {
    const input = e as unknown as Input
    const cwd = await $.session.cwd()
    const isMain = e.agentId === undefined
    const noteFiles = async (paths: string[]): Promise<void> => {
      if (isMain && paths.length) {
        await update($, turn, t => ({ ...t, files: [...new Set([...t.files, ...paths])] }))
      }
    }

    if (e.tool === ToolName.TodoWrite) {
      await update($, todos, () => (input.todos ?? []) as Todo[])
    }

    const callId = typeof input.tool_use_id === 'string' ? input.tool_use_id : undefined
    if (isMain && callId !== undefined) {
      tracker.tag(callId)
    }
    const startedMs = Date.now()
    const ran = await next(e)
    if (callId !== undefined) {
      await update($, memberOf(callMs, { requestId: callId }), () => Date.now() - startedMs)
    }
    const isFailed = ran.deny !== undefined || ran.isError === true
    if (isMain && e.tool !== ToolName.Poll) {
      await update($, turn, t => ({ ...t, tools: t.tools + 1, failed: t.failed + (isFailed ? 1 : 0), uses: countUse(t.uses, e.tool) }))
    }
    const noteLines = async (changes: readonly FileChange[]): Promise<void> => {
      if (isMain && changes.length) {
        await update($, turn, t => ({
          ...t,
          added: (t.added ?? 0) + changes.reduce((n, c) => n + c.added, 0),
          removed: (t.removed ?? 0) + changes.reduce((n, c) => n + c.removed, 0),
        }))
      }
    }
    if (isFailed) return ran
    const result = ran.result && typeof ran.result === 'object' ? (ran.result as Input) : undefined

    if (isEditTool(e.tool) && result) {
      const c = changeOf(e.tool, result, cwd, input)
      if (c) {
        await update($, files, list => merge(list, c))
        await noteFiles([c.path])
        await noteLines([c])
        focusDiff($, c.path)
      }
    } else if (e.tool === ToolName.Bash && typeof input.command === 'string') {
      const fromDiff = result ? bashChanges(result, cwd) : []
      const changed = fromDiff.length
        ? fromDiff
        : removedBy(input.command, cwd).map(path => ({ path, rel: relTo(cwd, path), kind: ChangeKind.Delete, added: 0, removed: 0 }))
      await update($, files, list => changed.reduce(merge, list))
      await noteFiles(changed.map(c => c.path))
      await noteLines(changed)
      changed.forEach(c => focusDiff($, c.path))

      const events = result ? gitEventsOf(result) : []
      if (isMain && events.length) {
        await update($, turn, t => ({ ...t, git: [...t.git, ...events] }))
      }
    }
    return ran
  })

  // Tool rows: one coloured line with the target and a short result, indented under the message they
  // belong to. A row that changed a file also gets 👁 (diff), ✎ (open in the editor) and ↗ (open on GitHub).
  // Output stays hidden unless ctrl+o is on.
  on('ui.render', { component: 'ToolUse' }, async ($, e, next) => {
    if (e.props.isExpanded) return next(e)
    const { Box } = $.ui.resolve(e)
    const call: Call = e.props
    if (isQuiet(call) || (await isPastRow($, e.props.tool_use_id))) return <Box />
    const cwd = await cwdOf($)
    const row = rowOf(call, cwd)
    const state = outcomeOf(call)

    // A second Update of a file already shown in this request folds into that file's row.
    const focus = row.focus
    const isUpdate = isEditTool(call.tool) && row.verb === 'Update' && state === Outcome.Ok && focus !== undefined
    if (isUpdate && isRepeatUpdate(e.props.tool_use_id, focus)) return <Box />
    const total = isUpdate ? (await read($, files)).find(f => f.path === focus) : undefined
    const editCount = isUpdate ? (updatesOf.get(focus) ?? 1) : 1
    if (total && editCount > 1) {
      row.added = total.added
      row.removed = total.removed
      row.tail = `${editCount} edits`
    }

    const callId = String(e.props.tool_use_id ?? row.target)
    const shown = foldReadRow(readFold, e.props.tool_use_id, call, row)
    if (!shown) {
      return <Box />
    }

    return rowView($, e, shown, state, callId, callId, (await read($, turn)).startedAt, await timeOf($, e.props.tool_use_id))
  })

  // The row already names the error, so the result block stays hidden too.
  on('ui.render', { component: 'ToolResult' }, async ($, e, next) => {
    if (e.props.isExpanded) return next(e)
    const { Box } = $.ui.resolve(e)
    return <Box />
  })

  // A past turn's prompt is its description: one line.
  on('ui.render', { component: 'UserMessage' }, async ($, e, next) => {
    if (!(await isPastRow($, e.requestId))) return next(e)
    return next({ ...e, props: { ...e.props, text: describeTurn(e.props.text) } })
  })

  // A past turn's replies are hidden; its closing line says what it used.
  on('ui.render', { component: 'AssistantMessage' }, async ($, e, next) => {
    if (!(await isPastRow($, e.requestId))) return next(e)
    const { Box } = $.ui.resolve(e)
    return <Box />
  })

  // A folded run of reads and searches names what it touched, not only how many. Any other run (shell
  // commands, REPL scripts, edits) lists each call as a row, so each is explained. Quiet calls such as Poll are left out.
  on('ui.render', { component: 'ToolGroup' }, async ($, e, next) => {
    if (e.props.isExpanded || e.props.calls.length === 0) return next(e)
    const { Box, Text } = $.ui.resolve(e)
    const calls: readonly Call[] = e.props.calls

    const visible = calls.filter(c => !isQuiet(c))
    if (visible.length === 0 || (await isPastRow($, (calls[0] as Input).tool_use_id))) return <Box />

    if (e.props.isCallsOnly !== true || !visible.every(c => toneOf(c.tool) === Tone.Look)) {
      const cwd = await cwdOf($)
      const startedAt = (await read($, turn)).startedAt
      const times = await Promise.all(visible.map(c => timeOf($, (c as Input).tool_use_id as string | undefined)))
      return (
        <Box flexDirection="column">
          {visible.map((c, i) => {
            const id = String((c as Input).tool_use_id ?? i)
            const row = rowOf(c, cwd)
            const isUpdate = isEditTool(c.tool) && row.verb === 'Update' && outcomeOf(c) === Outcome.Ok && row.focus !== undefined
            if (isUpdate && isRepeatUpdate((c as Input).tool_use_id, row.focus!)) return null
            const shown = foldReadRow(readFold, (c as Input).tool_use_id as string | undefined, c, row)
            if (!shown) {
              return null
            }
            return rowView($, e, shown, outcomeOf(c), `group:${id}`, id, startedAt, times[i])
          })}
        </Box>
      )
    }

    readFold.breakRun()
    const state = groupOutcome(visible)
    const groupMs = (await Promise.all(visible.map(c => timeOf($, (c as Input).tool_use_id as string | undefined)))).reduce<number>((n, ms) => n + (ms ?? 0), 0)
    const groupClock = state === Outcome.Running ? '' : shownClock(groupMs)

    return (
      <Box>
        <Text>
          <Text>{INDENT}</Text>
          <Text color={GLYPH_COLOR[state]}>{GLYPH[state]}</Text>
          {groupParts(visible).map((p, i) => (
            <Text key={String(i)}>
              {i > 0 ? <Text dimColor> ·</Text> : null}
              <Text color={TONE_COLOR[p.tone]} bold> {p.verb}</Text>
              {p.targets ? <Text> {p.targets}</Text> : null}
            </Text>
          ))}
          {groupClock ? <Text color={GREY}> - {groupClock}</Text> : null}
        </Text>
      </Box>
    )
  })

  // The closing line says what the turn did, not only how long it took.
  on('ui.render', { component: 'TurnDuration' }, async ($, e, next) => {
    if (e.props.isExpanded || e.props.waitingFor) return next(e)
    const summary = (await read($, turns)).findLast(t => t.durationMs === e.props.durationMs)
    if (!summary) return next(e)
    const { Box, Button, Text } = $.ui.resolve(e)
    const startedAt = summary.startedAt
    const hasChanges = summary.files.length > 0 && startedAt !== undefined
    if (isPastTurn(summary.seq, await read($, current))) {
      const c = collapsedTurn(e.props.word, summary)
      return (
        <Box>
          <Text>
            <Text>{INDENT}</Text>
            <Text color={TONE_COLOR[Tone.Meta]}>{c.uses}</Text>
            {c.added || c.removed ? <Text color="success"> +{c.added}</Text> : null}
            {c.added || c.removed ? <Text color="error">/-{c.removed}</Text> : null}
            <Text> </Text>
          </Text>
          {hasChanges ? <Button key={`eye:turn:${startedAt}`} plain label={EYE} dimColor onPress={() => toggleDiffPanel($, turnArgs(startedAt))} /> : null}
          <Text color={GREY}>{hasChanges ? ' ' : ''}{c.clock}</Text>
        </Box>
      )
    }
    return (
      <Box>
        <Text>
          {turnParts(e.props.word, summary).map((p, i) => (
            <Text key={String(i)}>
              {i > 0 ? <Text dimColor> · </Text> : null}
              <Text color={PART_COLOR[p.kind]} dimColor={!PART_COLOR[p.kind]}>{p.text}</Text>
            </Text>
          ))}
          {hasChanges ? <Text> </Text> : null}
        </Text>
        {hasChanges ? <Button key={`eye:turn:${startedAt}`} plain label={EYE} dimColor onPress={() => toggleDiffPanel($, turnArgs(startedAt))} /> : null}
      </Box>
    )
  })

  // While a plan runs, the spinner names the step in progress, not a random word.
  on('ui.render', { component: 'Spinner' }, async ($, e, next) => {
    const current = (await read($, todos)).find(t => t.status === 'in_progress')
    if (!current || e.props.message !== null) return next(e)
    return next({ ...e, props: { ...e.props, word: clip(current.activeForm, 60) } })
  })

  // A diff pasted in a reply folds to one line. When it names a file changed in this request, 👁
  // opens the targeted panel on the turn that is running (or ran last), which shows the real diff.
  on('ui.render', { component: 'CodeBlock' }, async ($, e, next) => {
    if (!e.props.isClosed || !isDiffFence(e.props.language, e.props.source)) return next(e)
    const diff = parseFenceDiff(e.props.source)
    const target = changedIn(diff, await read($, files))[0]
    const startedAt = (await read($, turn)).startedAt
    const { Box, Button, Text } = $.ui.resolve(e)

    return (
      <Box>
        <Text>
          <Text color="claude" bold>Diff</Text>
          <Text>  {fenceLine(diff).names}</Text>
          <Text color="success"> +{diff.added}</Text>
          <Text color="error">/-{diff.removed}</Text>
          <Text dimColor>{target ? ' ' : ' · folded, /copy for the text'}</Text>
        </Text>
        {target ? (
          <Button key={`eye:${target.path}`} plain label={EYE} dimColor onPress={() => toggleDiffPanel($, editArgs(`fold:${target.path}`, target.path, startedAt))} />
        ) : null}
      </Box>
    )
  })
}
