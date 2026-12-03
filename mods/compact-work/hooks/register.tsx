import { atom, read, update } from 'claude-code'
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
  emptyTurn,
  fenceLine,
  GLYPH,
  gitEventsOf,
  groupOutcome,
  groupParts,
  isDiffFence,
  isEditTool,
  isQuiet,
  Outcome,
  outcomeOf,
  parseFenceDiff,
  relTo,
  type Input,
  type Row,
  rowOf,
  Tone,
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

const MAX_TURNS = 200
const EYE = '👁'

const INSTRUCTION = [
  'Use TodoWrite for any task of 3+ steps; name each step by what it does ("Adding a button to x/y", "Implementing AC D: Eat Pasta").',
  'Do not paste diffs into your replies; the diff column shows the files you changed.',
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

const PART_COLOR: Record<TurnPartKind, string | undefined> = {
  [TurnPartKind.Duration]: undefined,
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

  // A new request starts a new file list; the plan stays.
  on('prompt.submit', async ($, e, next) => {
    await update($, files, () => [])
    return next(e)
  })

  // Each main-loop turn counts its own work; the closing line reads it back by duration.
  on('turn.start', async ($, e, next) => {
    if (e.agentId === undefined) {
      await update($, turn, () => emptyTurn())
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

    const ran = await next(e)
    const isFailed = ran.deny !== undefined || ran.isError === true
    if (isMain && e.tool !== ToolName.Poll) {
      await update($, turn, t => ({ ...t, tools: t.tools + 1, failed: t.failed + (isFailed ? 1 : 0) }))
    }
    if (isFailed) return ran
    const result = ran.result && typeof ran.result === 'object' ? (ran.result as Input) : undefined

    if (isEditTool(e.tool) && result) {
      const c = changeOf(e.tool, result, cwd, input)
      if (c) {
        await update($, files, list => merge(list, c))
        await noteFiles([c.path])
        focusDiff($, c.path)
      }
    } else if (e.tool === ToolName.Bash && typeof input.command === 'string') {
      const fromDiff = result ? bashChanges(result, cwd) : []
      const changed = fromDiff.length
        ? fromDiff
        : removedBy(input.command, cwd).map(path => ({ path, rel: relTo(cwd, path), kind: ChangeKind.Delete, added: 0, removed: 0 }))
      await update($, files, list => changed.reduce(merge, list))
      await noteFiles(changed.map(c => c.path))
      changed.forEach(c => focusDiff($, c.path))

      const events = result ? gitEventsOf(result) : []
      if (isMain && events.length) {
        await update($, turn, t => ({ ...t, git: [...t.git, ...events] }))
      }
    }
    return ran
  })

  // Tool rows: one coloured line with the target and a short result, and 👁 on a row that changed a
  // file, which jumps the diff column there. Output stays hidden unless ctrl+o is on.
  on('ui.render', { component: 'ToolUse' }, async ($, e, next) => {
    if (e.props.isExpanded) return next(e)
    const { Box, Button, Text } = $.ui.resolve(e)
    const call: Call = e.props
    if (isQuiet(call)) return <Box />
    const state = outcomeOf(call)
    const row: Row = rowOf(call, await cwdOf($))
    const focus = row.focus

    return (
      <Box>
        <Text>
          <Text color={GLYPH_COLOR[state]}>{GLYPH[state]} </Text>
          <Text color={TONE_COLOR[row.tone]} bold>{row.verb}</Text>
          {row.target ? <Text>  {row.target}</Text> : null}
          {row.added !== undefined ? <Text color="success"> +{row.added}</Text> : null}
          {row.removed !== undefined ? <Text color="error">/-{row.removed}</Text> : null}
          {row.tail ? <Text color={TAIL_COLOR[state]} dimColor={!TAIL_COLOR[state]}> · {row.tail}</Text> : null}
          {focus ? <Text> </Text> : null}
        </Text>
        {focus ? (
          <Button key={`eye:${e.props.tool_use_id}`} plain label={EYE} dimColor onPress={() => focusDiff($, focus)} />
        ) : null}
      </Box>
    )
  })

  // The row already names the error, so the result block stays hidden too.
  on('ui.render', { component: 'ToolResult' }, async ($, e, next) => {
    if (e.props.isExpanded) return next(e)
    const { Box } = $.ui.resolve(e)
    return <Box />
  })

  // A folded run of reads and searches names what it touched, not only how many.
  on('ui.render', { component: 'ToolGroup' }, async ($, e, next) => {
    if (e.props.isExpanded || e.props.isCallsOnly !== true || e.props.calls.length === 0) return next(e)
    const { Box, Text } = $.ui.resolve(e)
    const state = groupOutcome(e.props.calls)

    return (
      <Box>
        <Text>
          <Text color={GLYPH_COLOR[state]}>{GLYPH[state]}</Text>
          {groupParts(e.props.calls).map((p, i) => (
            <Text key={String(i)}>
              {i > 0 ? <Text dimColor> ·</Text> : null}
              <Text color={TONE_COLOR[p.tone]} bold> {p.verb}</Text>
              {p.targets ? <Text> {p.targets}</Text> : null}
            </Text>
          ))}
        </Text>
      </Box>
    )
  })

  // The closing line says what the turn did, not only how long it took.
  on('ui.render', { component: 'TurnDuration' }, async ($, e, next) => {
    if (e.props.isExpanded || e.props.waitingFor) return next(e)
    const summary = (await read($, turns)).findLast(t => t.durationMs === e.props.durationMs)
    if (!summary) return next(e)
    const { Box, Text } = $.ui.resolve(e)
    return (
      <Box>
        <Text>
          {turnParts(e.props.word, summary).map((p, i) => (
            <Text key={String(i)}>
              {i > 0 ? <Text dimColor> · </Text> : null}
              <Text color={PART_COLOR[p.kind]} dimColor={!PART_COLOR[p.kind]}>{p.text}</Text>
            </Text>
          ))}
        </Text>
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
  // jumps the diff column there, which shows the real diff.
  on('ui.render', { component: 'CodeBlock' }, async ($, e, next) => {
    if (!e.props.isClosed || !isDiffFence(e.props.language, e.props.source)) return next(e)
    const diff = parseFenceDiff(e.props.source)
    const target = changedIn(diff, await read($, files))[0]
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
          <Button key={`eye:${target.path}`} plain label={EYE} dimColor onPress={() => focusDiff($, target.path)} />
        ) : null}
      </Box>
    )
  })
}
