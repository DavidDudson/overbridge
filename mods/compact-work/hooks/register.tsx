import { atom, read, update } from 'claude-code'
import type { Register } from 'claude-code'

import type { FileChange, Todo } from '../types'

const outcome = atom({ plugin: 'compact-work', key: 'outcome' } as const, null)
const files = atom({ plugin: 'compact-work', key: 'files' } as const, [], {
  shape: 'files-1',
})
const todos = atom({ plugin: 'compact-work', key: 'todos' } as const, [], {
  shape: 'todos-1',
})

const OUTCOME_RE = /^[ \t]*Outcome:[ \t]*(.+)$/im
const MAX_FILES = 8
const MAX_UPCOMING = 3

const INSTRUCTION = [
  'Start each task with one line: "Outcome: <what you are achieving, under 12 words>".',
  'Use TodoWrite for any task of 3+ steps; name each step by what it does ("Adding a button to x/y", "Implementing AC D: Eat Pasta").',
  'Do not paste diffs into your replies; the UI lists the files you changed.',
].join(' ')

type Input = Record<string, any>

const clip = (s: unknown, n = 80): string => {
  const line = String(s ?? '').split('\n')[0]!.trim()
  return line.length > n ? line.slice(0, n - 1) + '…' : line
}

const relTo = (cwd: string, path: string): string =>
  cwd && path.startsWith(cwd + '/') ? path.slice(cwd.length + 1) : path

const absOf = (cwd: string, path: string): string =>
  path.startsWith('/') ? path : cwd + '/' + path

const countPatch = (patch: unknown): { added: number; removed: number } => {
  let added = 0
  let removed = 0
  if (Array.isArray(patch))
    for (const hunk of patch)
      for (const line of (hunk?.lines ?? []) as string[]) {
        if (line.startsWith('+')) added++
        else if (line.startsWith('-')) removed++
      }
  return { added, removed }
}

/** The change one finished Edit or Write made, from the tool's own result. */
const changeOf = (
  tool: string,
  result: Input,
  cwd: string,
  input: Input,
): FileChange | undefined => {
  const raw = input.file_path ?? input.notebook_path ?? result.filePath
  if (!raw) return undefined
  const path = absOf(cwd, String(raw))
  const git = result.gitDiff
  const patch = countPatch(result.structuredPatch)
  const isCreate = tool === 'Write' && (result.type === 'create' || result.originalFile === null)
  const added = git?.additions ?? (isCreate ? String(result.content ?? '').replace(/\n$/, '').split('\n').length : patch.added)
  const removed = git?.deletions ?? patch.removed
  return { path, rel: relTo(cwd, path), kind: isCreate ? 'create' : 'update', added, removed }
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
  if (!prev || c.kind === 'delete') return [...rest, c]
  return [
    ...rest,
    {
      ...c,
      kind: prev.kind === 'create' ? 'create' : c.kind,
      added: prev.added + c.added,
      removed: prev.removed + c.removed,
    },
  ]
}

const fileLine = (f: FileChange): string =>
  f.kind === 'delete'
    ? `Deleted ${f.rel}`
    : f.kind === 'create'
      ? `Created ${f.rel} +${f.added}`
      : `Update ${f.rel} +${f.added}/-${f.removed}`

const progress = (list: Todo[]): { done: number; total: number; current?: Todo } => ({
  done: list.filter(t => t.status === 'completed').length,
  total: list.length,
  current: list.find(t => t.status === 'in_progress'),
})

/** One line for a tool call: what it did, not what it printed. */
const summarize = (tool: string, input: Input, output: any): string => {
  switch (tool) {
    case 'Edit':
    case 'Write':
    case 'MultiEdit': {
      const name = String(input.file_path ?? '').split('/').slice(-2).join('/')
      const c = output && typeof output === 'object' ? changeOf(tool, output, '', input) : undefined
      if (!c) return `${tool === 'Write' ? 'Write' : 'Update'} ${name}`
      return `${c.kind === 'create' ? 'Create' : 'Update'} ${name} +${c.added}/-${c.removed}`
    }
    case 'Bash':
      return `Bash  ${clip(input.description ?? input.command, 90)}`
    case 'Read':
      return `Read  ${String(input.file_path ?? '').split('/').slice(-2).join('/')}`
    case 'Grep':
    case 'Glob':
      return `${tool}  ${clip(input.pattern, 60)}`
    case 'TodoWrite': {
      const p = progress((input.todos ?? []) as Todo[])
      return `Plan  ${p.done}/${p.total}${p.current ? ' · ' + p.current.activeForm : ''}`
    }
    case 'Agent':
    case 'Task':
      return `Agent  ${clip(input.description, 80)}`
    case 'WebFetch':
      return `Fetch  ${clip(input.url, 80)}`
    case 'WebSearch':
      return `Search  ${clip(input.query, 80)}`
    default: {
      const first = Object.values(input).find(v => typeof v === 'string')
      return `${tool}${first ? '  ' + clip(first, 70) : ''}`
    }
  }
}

/** Tells overbridge's diff viewer a file changed: it re-reads git and jumps there. */
const diffFocusArgv = (path: string): string[] => ['overbridge', 'diff-focus', path]

export const register: Register = on => {
  on('prompt.compose', async ($, e, next) => {
    const out = await next(e)
    return {
      sections: [
        ...out.sections,
        { id: 'compact-work:outcome', text: INSTRUCTION, scope: 'session' as const },
      ],
    }
  })

  // A new request starts a new outcome and file list; the plan stays.
  on('prompt.submit', async ($, e, next) => {
    await update($, outcome, () => null)
    await update($, files, () => [])
    return next(e)
  })

  // The model's own "Outcome:" line becomes the headline.
  on('session.append', async ($, e, next) => {
    const msg = e.message as Input
    if (msg.type === 'assistant' && Array.isArray(msg.content))
      for (const block of msg.content)
        if (block?.type === 'text') {
          const m = OUTCOME_RE.exec(String(block.text ?? ''))
          if (m) {
            await update($, outcome, () => clip(m[1], 100))
            break
          }
        }
    return next(e)
  })

  on('tool.call', async ($, e, next) => {
    const input = e as unknown as Input
    const cwd = await $.session.cwd()

    if (e.tool === 'TodoWrite') {
      const list = (input.todos ?? []) as Todo[]
      await update($, todos, () => list)
      const p = progress(list)
      $.ui.status(
        p.total === 0 || p.done === p.total
          ? undefined
          : `${p.done}/${p.total} ${p.current?.activeForm ?? ''}`.trim(),
      )
      return next(e)
    }

    const ran = await next(e)
    if (ran.deny !== undefined || ran.isError === true) return ran

    if ((e.tool === 'Edit' || e.tool === 'Write' || e.tool === 'MultiEdit' || e.tool === 'NotebookEdit') && ran.result && typeof ran.result === 'object') {
      const c = changeOf(e.tool, ran.result as Input, cwd, input)
      if (c) {
        await update($, files, list => merge(list, c))
        void $.process.run(diffFocusArgv(c.path)).catch(() => undefined)
      }
    } else if (e.tool === 'Bash' && typeof input.command === 'string') {
      for (const path of removedBy(input.command, cwd)) {
        await update($, files, list =>
          merge(list, { path, rel: relTo(cwd, path), kind: 'delete', added: 0, removed: 0 }),
        )
        void $.process.run(diffFocusArgv(path)).catch(() => undefined)
      }
    }
    return ran
  })

  // Tool rows: one line, no output unless it failed or ctrl+o is on.
  on('ui.render', { component: 'ToolUse' }, async ($, e, next) => {
    if (e.props.isExpanded) return next(e)
    const { Box, Text } = $.ui.resolve(e)
    const input = (e.props.input ?? {}) as Input
    const out = e.props.output as any
    const glyph = e.props.isRunning ? '…' : e.props.isErrored || e.props.isInterrupted ? '✗' : '✓'

    return (
      <Box>
        <Text dimColor={!e.props.isErrored} color={e.props.isErrored ? 'red' : undefined}>
          {glyph} {summarize(e.props.tool, input, out)}
          {e.props.isErrored ? '  ' + clip(typeof out === 'string' ? out : '', 80) : ''}
        </Text>
      </Box>
    )
  })

  on('ui.render', { component: 'ToolResult' }, async ($, e, next) => {
    if (e.props.isExpanded || e.props.isErrored) return next(e)
    const { Box } = $.ui.resolve(e)
    return <Box />
  })

  // The Outcome line shows in the band, so the reply drops it.
  on('ui.render', { component: 'AssistantMessage' }, async ($, e, next) => {
    if (typeof e.props.text !== 'string' || !OUTCOME_RE.test(e.props.text)) return next(e)
    const text = e.props.text.replace(OUTCOME_RE, '').trim()
    if (text) return next({ ...e, props: { ...e.props, text } })
    const { Box } = $.ui.resolve(e)
    return <Box />
  })

  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    const goal = await read($, outcome)
    const changed = await read($, files)
    const plan = await read($, todos)
    if (!goal && changed.length === 0 && plan.length === 0) return next(e)

    const { Box, Button, Text } = $.ui.resolve(e)
    const p = progress(plan)
    const shown = changed.slice(-MAX_FILES)
    const upcoming = plan.filter(t => t.status === 'pending').slice(0, MAX_UPCOMING)

    return (
      <Box flexDirection="column">
        {goal && <Text bold>{goal}</Text>}
        {changed.length > shown.length && (
          <Text dimColor>  … {changed.length - shown.length} earlier</Text>
        )}
        {shown.map(f => (
          <Button key={f.path} label={'- ' + fileLine(f)} onPress={() => void $.process.run(diffFocusArgv(f.path)).catch(() => undefined)} />
        ))}
        {p.total > 0 && p.done < p.total && (
          <Text dimColor>
            Plan {p.done}/{p.total}
            {p.current ? ' · ' + p.current.activeForm : ''}
            {upcoming.length ? ' · next: ' + upcoming.map(t => t.content).join(' → ') : ''}
          </Text>
        )}
      </Box>
    )
  })
}
