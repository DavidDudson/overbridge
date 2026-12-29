import { atom, memberOf, read, update } from 'claude-code'

import {
  absOf,
  bashChanges,
  ChangeKind,
  changedIn,
  changeOf,
  clip,
  CollapsedKind,
  collapsedParts,
  countUse,
  createReadFold,
  createTurnTracker,
  describeTurn,
  Door,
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
  visibleCalls,
  linesOf,
  Outcome,
  outcomeOf,
  parseFenceDiff,
  relTo,
  rowOf,
  shownClock,
  Tone,
  toneOf,
  ToolName,
  TurnPartKind,
  turnParts,
} from './summary.mjs'
import { createPollGate, PollCost, pollPlanOf } from './poll-gate.mjs'
import { createScriptLedger, scriptRows } from './repl-rows.mjs'

const files = atom({ plugin: 'compact-work', key: 'files' }, [], {
  shape: 'files-1',
})
const todos = atom({ plugin: 'compact-work', key: 'todos' }, [], {
  shape: 'todos-1',
})
const turn = atom({ plugin: 'compact-work', key: 'turn' }, emptyTurn(), {
  shape: 'turn-1',
})
const turns = atom({ plugin: 'compact-work', key: 'turns' }, [], {
  shape: 'turns-1',
})

const currentTurn = atom({ plugin: 'compact-work', key: 'currentTurn' }, 0, {
  shape: 'currentTurn-1',
})
/** One member per tool_use_id (`memberOf`), so a row redraws when its own time lands and no other. */
const callMs = atom({ plugin: 'compact-work', key: 'callMs' }, 0, {
  shape: 'callMs-1',
})

/** A REPL script's row data, one member per REPL call id. */
const scriptOf = atom({ plugin: 'compact-work', key: 'scriptOf' }, null, {
  shape: 'scriptOf-1',
})
/** The REPL call an inner call belongs to, one member per inner call id; such a call draws under its script's row. */
const parentOf = atom({ plugin: 'compact-work', key: 'parentOf' }, '', {
  shape: 'parentOf-1',
})

const ledger = createScriptLedger()

const MAX_TURNS = 200

/** Tags live in this module, so rows drawn before a reload show in full. */
const tracker = createTurnTracker()

/** True when the row or call `id` belongs to a past turn. Reads `current`, so the row redraws as the turn moves on. */
const isPastRow = async ($, id) => {
  const turnNumber = id === undefined ? undefined : tracker.turnOf(id)
  return turnNumber !== undefined && isPastTurn(turnNumber, await read($, currentTurn))
}

/** Publishes the tracker's turn, which redraws every row that reads it. */
const syncTurn = async ($) => {
  await update($, currentTurn, () => tracker.current())
}

/** A tool call's id as the engine hands it in a group or event; the types leave it loose. */
const idOf = (call) => {
  const id = call.tool_use_id
  return typeof id === 'string' ? id : undefined
}

const isOwned = async ($, id) => id !== undefined && (await read($, memberOf(parentOf, { requestId: id }))) !== ''

const scriptAt = async ($, call) =>
  call.tool === ToolName.Repl && idOf(call) !== undefined ? read($, memberOf(scriptOf, { requestId: idOf(call) })) : null

const timeOf = async ($, id) => {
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
const firstUpdate = new Map()
const hiddenRows = new Map()
const updatesOf = new Map()

const resetUpdates = () => {
  firstUpdate.clear()
  updatesOf.clear()
}

/** True when this Update row repeats an earlier one to the same file (and so draws nothing); counts it otherwise. */
const isRepeatUpdate = (id, path) => {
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

/** The main loop's polling since the last prompt. A reload starts it over, which only gives more slack. */
const pollGate = createPollGate()

/** Calls whose rows and results must always draw in full: the user has to read them, so no collapse applies. */
const exposedCalls = new Set()

const isExposedTool = (tool) => tool === ToolName.AskUserQuestion

/** A result draws in full when its call was a question, or when the mod never saw the call (a reload or resume): rows with no known turn draw in full. */
const isExposedResult = (id) =>
  id !== undefined && (exposedCalls.has(id) || tracker.turnOf(id) === undefined)

const EYE = '👁'

const INSTRUCTION = [
  'Use TodoWrite for any task of 3+ steps; name each step by what it does ("Adding a button to x/y", "Implementing AC D: Eat Pasta").',
  'Do not paste diffs into your replies; the diff column shows the files you changed.',
  'Text you write between a tool result and your next tool call can reach the user only as a one-line summary. Never put a table or anything else they must read in full there: put it in the reply that ends the turn, or, when they need it to answer a question, as plain text in the AskUserQuestion option descriptions (Markdown tables do not render there).',
  'Before each tool call, or each batch of calls made together, write one short line saying why you are making it (the goal it serves, not the command). The row under it shows what.',
  'Give every REPL call a `description` saying why it runs: its row shows that and what the script did, never the code.',
  'Polling (Poll, sleep, re-reading an output file, any wait loop) always gets that line too: name what you are waiting for and why it is worth waiting on, never a bare "Checking again".',
  'Results of commands and scripts you start arrive on their own when they end; end the turn or call Poll once instead of a loop, and put what you need from a result in the script\'s return value so the REPL row shows it.',
  'A wait a skill step requires needs no ask: Poll while your subagents and the CodeRabbit review run, and call propose_review straight away, since the user decides in the pane it opens.',
  'Before any other polling or waiting that may last more than 1 minute in total, ask the user for permission with AskUserQuestion, saying what you would wait for, why, and for how long; poll only after they agree. The mod refuses such polling past 1 minute since the last prompt until such a question has been answered.',
].join(' ')

/** Theme keys, so the colours follow the person's theme. */
const GLYPH_COLOR = {
  [Outcome.Running]: 'claude',
  [Outcome.Ok]: 'success',
  [Outcome.Warn]: 'warning',
  [Outcome.Failed]: 'error',
}

const TONE_COLOR = {
  [Tone.Look]: 'suggestion',
  [Tone.Change]: 'claude',
  [Tone.Run]: 'bashBorder',
  [Tone.Agent]: 'planMode',
  [Tone.Meta]: 'permission',
}

/** Times (a call's, a turn's) are drawn in the theme's grey. */
const GREY = 'inactive'

const PART_COLOR = {
  [TurnPartKind.Duration]: GREY,
  [TurnPartKind.Tools]: 'suggestion',
  [TurnPartKind.Failed]: 'error',
  [TurnPartKind.Files]: 'claude',
  [TurnPartKind.Git]: 'merged',
}

const COLLAPSED_COLOR = {
  [CollapsedKind.Uses]: TONE_COLOR[Tone.Meta],
  [CollapsedKind.Added]: 'success',
  [CollapsedKind.Removed]: 'error',
  [CollapsedKind.Failed]: 'error',
  [CollapsedKind.Git]: 'merged',
  [CollapsedKind.Clock]: GREY,
}

const TAIL_COLOR = {
  [Outcome.Warn]: 'warning',
  [Outcome.Failed]: 'error',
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

const merge = (list, c) => {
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
const toggleDiffPanel = ($, args) =>
  void $.process.run(['overbridge', 'diff', 'panel', 'toggle', ...args]).catch(() => undefined)

/** The first turn a tool call was seen in, so a button on an older row opens the turn that call belonged to. */
const turnOf = new Map()

const turnArgs = (startedAt) => (startedAt === undefined ? [] : ['--turn-at', String(startedAt)])

/** What 👁 on a row that changed `path` opens: that call's edit, falling back to the file in the turn it ran in. */
const editArgs = (id, path, startedAt) => {
  if (startedAt !== undefined && !turnOf.has(id)) turnOf.set(id, startedAt)
  return ['--edit', id, '--path', path, ...turnArgs(turnOf.get(id))]
}

/** Tells overbridge's diff viewer a file changed: it re-reads git and jumps there. A failure is not the agent's concern. */
const focusDiff = ($, path) =>
  void $.process.run(['overbridge', 'diff', 'focus', path]).catch(() => undefined)

const cwdOf = async ($) => {
  try {
    return await $.session.cwd()
  } catch {
    return ''
  }
}

/** Tool rows sit this far in, so they read as belonging to the message above. */
const INDENT = '  '

/** Opens `path` in the editor or on GitHub, as the links in replies do. */
const openFile = ($, path, via) =>
  void $.process.run(['overbridge', 'diff', 'open', `--${via}`, path]).catch(() => undefined)

/** One row as parts, with the buttons for the file it changed. */
const rowView = ($, e, row, state, key, callId, startedAt, ms, indent = INDENT) => {
  const { Box, Button, Text } = $.ui.resolve(e)
  const focus = row.focus
  const clock = state === Outcome.Running ? '' : shownClock(ms)

  return (
    <Box>
      <Text>
        <Text>{indent}</Text>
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

/** A script's row, with its failed calls and changed files under it. */
const scriptView = ($, e, call, script, startedAt) => {
  const { Box } = $.ui.resolve(e)
  const id = idOf(call)
  const { state, head, under } = scriptRows(call.input, script)
  return (
    <Box flexDirection="column">
      {rowView($, e, head, state, `script:${id}`, id, startedAt, script.ms)}
      {under.map((u, i) => rowView($, e, u.row, u.state, `script:${id}:${i}`, u.id, startedAt, undefined, INDENT + INDENT))}
    </Box>
  )
}

// A folded run of reads and searches names what it touched, not only how many. Any other run (shell
// commands, REPL scripts, edits) lists each call as a row, so each is explained. Quiet calls such as Poll are left out.
// claude plugin validate accepts a hook passed by name only when it is declared at module scope
const drawGroup = async ($, e, next) => {
  if (e.props.isExpanded || e.props.calls.length === 0) return next(e)
  const { Box, Text } = $.ui.resolve(e)
  const calls = e.props.calls

  // A question is drawn by the engine in full; the rest of its group keeps its rows.
  const exposed = calls.filter(c => isExposedTool(c.tool))
  if (exposed.length === calls.length) return next(e)
  if (exposed.length > 0) {
    const rest = calls.filter(c => !isExposedTool(c.tool))
    return (
      <Box flexDirection="column">
        {await next({ ...e, props: { ...e.props, calls: exposed } })}
        {await drawGroup($, { ...e, props: { ...e.props, calls: rest } }, next)}
      </Box>
    )
  }

  // Past-turn rows go one by one: a group can run on past a turn boundary (a Poll that started a new turn), and the calls after it still draw.
  const past = await Promise.all(calls.map(c => isPastRow($, idOf(c))))
  const owned = await Promise.all(calls.map(c => isOwned($, idOf(c))))
  const visible = visibleCalls(calls, past.map((p, i) => p || owned[i]), isQuiet)
  if (visible.length === 0) return <Box />
  const times = await Promise.all(visible.map(c => timeOf($, idOf(c))))

  if (e.props.isCallsOnly !== true || !visible.every(c => toneOf(c.tool) === Tone.Look)) {
    const cwd = await cwdOf($)
    const startedAt = (await read($, turn)).startedAt
    const scripts = await Promise.all(visible.map(c => scriptAt($, c)))
    return (
      <Box flexDirection="column">
        {visible.map((c, i) => {
          if (scripts[i]) {
            readFold.breakRun()
            return scriptView($, e, c, scripts[i], startedAt)
          }
          const id = String(c.tool_use_id ?? i)
          const row = rowOf(c, cwd)
          const isUpdate = isEditTool(c.tool) && row.verb === 'Update' && outcomeOf(c) === Outcome.Ok && row.focus !== undefined
          if (isUpdate && isRepeatUpdate(c.tool_use_id, row.focus)) return null
          const shown = foldReadRow(readFold, c.tool_use_id, c, row)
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
  const groupMs = times.reduce((n, ms) => n + (ms ?? 0), 0)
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
}

export const register = (on, options) => {
  on('prompt.compose', async ($, e, next) => {
    const out = await next(e)
    return {
      sections: [
        ...out.sections,
        { id: 'compact-work:instruction', text: INSTRUCTION, scope: 'session' },
      ],
    }
  })

  const collapses = options.collapsePastTurns !== false
  const limitsPolling = options.limitPolling !== false

  on('session.start', async ($, e, next) => {
    tracker.resume(await read($, currentTurn))
    return next(e)
  })

  // Each main-loop row is tagged with its turn; a typed prompt opens the next turn, which collapses the one before.
  on('session.append', async ($, e, next) => {
    if (e.agentId === undefined) {
      for (const block of Array.isArray(e.message?.content) ? e.message.content : []) {
        if (block.type === 'tool_use' && block.name === ToolName.Repl) tracker.tag(block.id)
      }
      const { scripts, owned } = ledger.append(e)
      for (const [id, script] of scripts) {
        await update($, memberOf(scriptOf, { requestId: id }), () => ({ ...script, kids: [...script.kids] }))
      }
      for (const [id, parent] of owned) {
        await update($, memberOf(parentOf, { requestId: id }), () => parent)
      }
      if (e.door === Door.Prompt) {
        const moved = tracker.onPrompt(e.uuid)
        if (moved && collapses) {
          await syncTurn($)
        }
      } else {
        tracker.tag(e.uuid)
      }
    }
    return next(e)
  })

  // A call's time runs from when it was allowed, so a permission prompt's wait is not counted.
  on('tool.run', async ($, e, next) => {
    const callId = idOf(e)
    if (e.agentId !== undefined || callId === undefined) {
      return next(e)
    }
    const startedMs = Date.now()
    try {
      return await next(e)
    } finally {
      await update($, memberOf(callMs, { requestId: callId }), () => Date.now() - startedMs)
    }
  })

  // A new request starts a new file list; the plan stays.
  on('prompt.submit', async ($, e, next) => {
    await update($, files, () => [])
    resetUpdates()
    readFold.breakRun()
    pollGate.reset()
    return next(e)
  })

  // Each main-loop turn counts its own work; the closing line reads it back by duration.
  on('turn.start', async ($, e, next) => {
    if (e.agentId === undefined) {
      const moved = tracker.onTurnStart()
      if (moved && collapses) {
        await syncTurn($)
      }
      await update($, turn, () => ({ ...emptyTurn(), startedAt: Date.now(), turnNumber: tracker.current() }))
    }
    return next(e)
  })

  on('turn.complete', async ($, e, next) => {
    if (e.agentId === undefined) {
      tracker.onTurnEnd()
      if (e.isAborted) {
        await update($, todos, () => [])
      }
      const done = { ...(await read($, turn)), durationMs: e.durationMs }
      await update($, turns, list => [...list, done].slice(-MAX_TURNS))
    } else {
      pollGate.agentEnded(e.agentId)
    }
    return next(e)
  })

  on('tool.call', async ($, e, next) => {
    const input = e
    const cwd = await $.session.cwd()
    const isMain = e.agentId === undefined
    const noteFiles = async (paths) => {
      if (isMain && paths.length) {
        await update($, turn, t => ({ ...t, files: [...new Set([...t.files, ...paths])] }))
      }
    }

    if (e.tool === ToolName.TodoWrite) {
      await update($, todos, () => (input.todos ?? []))
    }

    const callId = idOf(e)
    if (isMain && callId !== undefined) {
      tracker.tag(callId)
    }
    if (callId !== undefined && e.tool === ToolName.AskUserQuestion) {
      exposedCalls.add(callId)
    }
    const isGated = isMain && limitsPolling
    const plan = pollPlanOf(e.tool, input)
    const denial = isGated ? pollGate.denialFor(plan, Date.now()) : undefined
    if (denial !== undefined) {
      return { deny: denial }
    }
    // Read before the call runs: the wait it was for may be over by the time it returns.
    const startedMs = Date.now()
    const isFree = pollGate.isFree(plan, startedMs)
    if (isMain && callId !== undefined) {
      pollGate.callStarted(e.tool, callId)
    }
    let ran
    try {
      ran = await next(e)
    } finally {
      if (isMain && callId !== undefined) {
        pollGate.callEnded(callId, ran?.result, Date.now())
      }
    }
    const isFailed = ran.deny !== undefined || ran.isError === true
    if (isMain && callId !== undefined) {
      ledger.note({ id: callId, tool: e.tool, input, output: ran.deny ?? ran.result, isErrored: isFailed, cwd })
    }
    if (isGated && !isFree) {
      pollGate.ran(plan, startedMs, Date.now())
    }
    if (isGated && e.tool === ToolName.AskUserQuestion && !isFailed) {
      pollGate.answered(input)
    }
    if (isMain && e.tool !== ToolName.Poll) {
      await update($, turn, t => ({ ...t, tools: t.tools + 1, failed: t.failed + (isFailed ? 1 : 0), uses: countUse(t.uses, e.tool) }))
    }
    const noteLines = async (changes) => {
      if (isMain && changes.length) {
        const lines = linesOf(changes)
        await update($, turn, t => ({ ...t, added: (t.added ?? 0) + lines.added, removed: (t.removed ?? 0) + lines.removed }))
      }
    }
    if (isFailed) return ran
    const result = ran.result && typeof ran.result === 'object' ? ran.result : undefined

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
    const call = e.props
    if (isExposedTool(call.tool)) return next(e)
    if (isQuiet(call) || (await isPastRow($, e.props.tool_use_id)) || (await isOwned($, e.props.tool_use_id))) return <Box />
    const script = await scriptAt($, call)
    if (script) {
      readFold.breakRun()
      return scriptView($, e, call, script, (await read($, turn)).startedAt)
    }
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

  // The row already names the error, so the result block stays hidden too. A question's answer is never hidden.
  on('ui.render', { component: 'ToolResult' }, async ($, e, next) => {
    if (e.props.isExpanded || isExposedResult(e.props.tool_use_id)) return next(e)
    const { Box } = $.ui.resolve(e)
    return <Box />
  })

  // A past turn's prompt is its description: one line.
  on('ui.render', { component: 'UserMessage' }, async ($, e, next) => {
    if (e.props.isExpanded || !(await isPastRow($, e.requestId))) {
      return next(e)
    }
    return next({ ...e, props: { ...e.props, text: describeTurn(e.props.text) } })
  })

  on('ui.render', { component: 'ToolGroup' }, drawGroup)

  // The closing line says what the turn did, not only how long it took.
  on('ui.render', { component: 'TurnDuration' }, async ($, e, next) => {
    if (e.props.isExpanded || e.props.waitingFor) return next(e)
    const summary = (await read($, turns)).findLast(t => t.durationMs === e.props.durationMs)
    if (!summary) return next(e)
    const { Box, Button, Text } = $.ui.resolve(e)
    const startedAt = summary.startedAt
    const hasChanges = summary.files.length > 0 && startedAt !== undefined
    if (isPastTurn(summary.turnNumber, await read($, currentTurn))) {
      const parts = collapsedParts(e.props.word, summary)
      const clock = parts.filter(p => p.kind === CollapsedKind.Clock)
      return (
        <Box>
          <Text>
            <Text>{INDENT}</Text>
            {parts
              .filter(p => p.kind !== CollapsedKind.Clock)
              .map((p, i) => (
                <Text key={String(i)}>
                  <Text dimColor>{p.sep}</Text>
                  <Text color={COLLAPSED_COLOR[p.kind]}>{p.text}</Text>
                </Text>
              ))}
            <Text> </Text>
          </Text>
          {hasChanges ? <Button key={`eye:turn:${startedAt}`} plain label={EYE} dimColor onPress={() => toggleDiffPanel($, turnArgs(startedAt))} /> : null}
          <Text color={GREY}>{clock.map(p => (hasChanges ? p.sep : '') + p.text).join('')}</Text>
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
