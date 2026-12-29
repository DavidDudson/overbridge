// What a REPL script did, gathered from the calls it made. A script's inner calls name no parent, so they are tied to it by
// transcript order: the REPL result says `(dispatched #N)`, and eval N's calls are appended after its `repl-eval` event.
import { changesOf, ChangeKind, clip, errorOf, folderFile, isEditTool, isToolWrapper, Outcome, rowOf, ToolName, toneOf } from './summary.mjs'

const INNER_ID = 'repl_'
const DISPATCHED_RE = /^\(dispatched #(\d+)\)/
const EVENT_RE = /<event\b([^>]*\bkind="repl-eval"[^>]*)>(?:\s*<log>[\s\S]*?<\/log>)*(?:\s*<error>\s*([^\n<]*))?/g
/** A `Poll` result names its real events; anything else event-shaped in it is quoted text. */
const NONCES_RE = /^<system>authentic event nonces for this delivery: ([^—<]*)—/
const COMMAND_TOOLS = new Set([ToolName.Bash, 'Monitor'])
const SEARCH_TOOLS = new Set([ToolName.Grep, ToolName.Glob])
const VERB_OF_KIND = { [ChangeKind.Create]: 'Create', [ChangeKind.Delete]: 'Delete', [ChangeKind.Update]: 'Update' }

const attrOf = (attrs, name) => new RegExp(`\\b${name}="([^"]*)"`).exec(attrs)?.[1]

const blocksOf = (message) => (Array.isArray(message?.content) ? message.content : [])

const textOf = (content) =>
  typeof content === 'string' ? content : Array.isArray(content) ? content.map(b => b?.text ?? '').join('\n') : ''

/** One inner call, cut to what its script's row needs. */
export const digestOf = ({ id, tool, input, output, isErrored, cwd }) => {
  const result = !isErrored && output && typeof output === 'object' ? output : undefined
  const changes = isErrored ? [] : changesOf(tool, input, result, cwd)
  const row = isErrored ? { ...rowOf({ tool, input }, cwd), tail: errorOf(output, { first: true }) } : undefined
  const read = tool === ToolName.Read ? String(input.file_path ?? '') : undefined
  return { id, tool, changes, row, read }
}

const plural = (n, word, many = word + 's') => `${n} ${n === 1 ? word : many}`

/** Each changed file once, with its line counts summed and the first call that changed it. */
export const changedFiles = (kids) => {
  const byPath = new Map()
  for (const kid of kids) {
    for (const c of kid.changes) {
      const prev = byPath.get(c.path)
      const kind = c.kind === ChangeKind.Delete || !prev || prev.kind === ChangeKind.Delete ? c.kind : prev.kind
      byPath.set(c.path, {
        path: c.path,
        id: prev?.id ?? kid.id,
        kind,
        added: (prev?.added ?? 0) + c.added,
        removed: (prev?.removed ?? 0) + c.removed,
      })
    }
  }
  return [...byPath.values()]
}

/** `2 commands · read 1 · edited 1 +4/-1 · 1 failed`. */
export const summaryOf = (kids) => {
  const count = (test) => kids.filter(test).length
  const commands = count(k => COMMAND_TOOLS.has(k.tool))
  const reads = new Set(kids.map(k => k.read).filter(Boolean)).size
  const searches = count(k => SEARCH_TOOLS.has(k.tool))
  const others = count(k => !COMMAND_TOOLS.has(k.tool) && !SEARCH_TOOLS.has(k.tool) && k.tool !== ToolName.Read && !isEditTool(k.tool))
  const files = changedFiles(kids)
  const added = files.reduce((n, f) => n + f.added, 0)
  const removed = files.reduce((n, f) => n + f.removed, 0)
  const failed = count(k => k.row)
  return [
    commands && plural(commands, 'command'),
    reads && `read ${reads}`,
    searches && plural(searches, 'search', 'searches'),
    files.length && `edited ${files.length} +${added}/-${removed}`,
    others && plural(others, 'tool'),
    failed && `${failed} failed`,
  ].filter(Boolean).join(' · ')
}

const changeRow = (file) => ({
  verb: VERB_OF_KIND[file.kind],
  tone: toneOf(ToolName.Edit),
  target: folderFile(file.path),
  added: file.added,
  removed: file.kind === ChangeKind.Create ? undefined : file.removed,
  tail: '',
  focus: file.kind === ChangeKind.Delete ? undefined : file.path,
})

/**
 * A script's row and the rows under it: failed calls, then changed files. `script` is `{ done, errored, ms, kids }`.
 * The row names the description and the summary, never the code.
 */
export const scriptRows = (input, script) => {
  const summary = summaryOf(script.kids)
  const why = clip(input?.description ?? '')
  const isFailed = script.errored || script.kids.some(k => k.row)
  const tail = [why && summary, script.error].filter(Boolean).join(' · ')
  return {
    state: isFailed ? Outcome.Failed : script.done ? Outcome.Ok : Outcome.Running,
    head: { verb: 'Run', tone: toneOf(ToolName.Repl), target: why || summary, tail },
    under: [
      ...script.kids.filter(k => k.row).map(k => ({ id: k.id, state: Outcome.Failed, row: k.row })),
      ...changedFiles(script.kids).map(f => ({ id: f.id, state: Outcome.Ok, row: changeRow(f) })),
    ],
  }
}

/**
 * Ties inner calls to the script that made them. A call that cannot be told apart (two scripts ended together) stays
 * unowned and draws its own row.
 */
export const createScriptLedger = () => {
  const scripts = new Map()
  const evals = new Map()
  const calls = new Map()
  const open = new Set()
  const seenEnds = new Set()
  /** Scripts that ended and whose inner calls have not arrived yet. */
  const unclaimed = new Set()
  /** The script that owns the inner calls being appended; undefined between batches, null when it cannot be told. */
  let owner

  const claimNext = (id) => {
    unclaimed.add(id)
    owner = undefined
  }

  const onEvents = (text, changed) => {
    const nonces = NONCES_RE.exec(text)?.[1].trim().split(/\s+/)
    for (const [, attrs, error] of text.matchAll(EVENT_RE)) {
      if (nonces && !nonces.includes(attrOf(attrs, 'nonce'))) continue
      const n = attrOf(attrs, 'eval')
      const id = evals.get(n)
      if (!seenEnds.has(n)) {
        seenEnds.add(n)
        claimNext(id ?? null)
      }
      if (!id) continue
      const script = scripts.get(id)
      script.done = true
      script.ms = Number(attrOf(attrs, 'ms') ?? 0) || script.ms
      if (error !== undefined) {
        script.errored = true
        script.error = errorOf(error, { first: true })
      }
      changed.add(id)
    }
  }

  const ownerNow = () => {
    if (owner !== undefined) return owner
    const candidates = unclaimed.size > 0 ? [...unclaimed] : [...open]
    unclaimed.clear()
    owner = candidates.length === 1 ? candidates[0] : null
    return owner
  }

  return {
    note(call) {
      if (call.id.startsWith(INNER_ID)) calls.set(call.id, digestOf(call))
    },

    /** One appended transcript row. Returns the scripts that changed and the calls newly tied to one. */
    append({ message, door, origin }) {
      const changed = new Set()
      const owned = []
      const blocks = blocksOf(message)

      if (message?.type === 'assistant') {
        for (const use of blocks.filter(b => b.type === 'tool_use')) {
          if (use.id.startsWith(INNER_ID)) {
            const id = ownerNow()
            const kid = calls.get(use.id)
            calls.delete(use.id)
            if (!id || !kid || use.name === ToolName.AskUserQuestion) continue
            scripts.get(id).kids.push(kid)
            owned.push([use.id, id])
            changed.add(id)
          } else if (use.name === ToolName.Repl && !isToolWrapper({ tool: use.name, input: use.input })) {
            scripts.set(use.id, { done: false, errored: false, ms: undefined, kids: [] })
            open.add(use.id)
          }
        }
        if (!blocks.some(b => b.id?.startsWith(INNER_ID))) {
          owner = undefined
          unclaimed.clear()
        }
      } else if (message?.type === 'user') {
        if (door === 'queue' && origin?.kind === 'engine') onEvents(textOf(message.content), changed)
        if (origin?.tool === ToolName.Poll) {
          for (const result of blocks.filter(b => b.type === 'tool_result')) onEvents(textOf(result.content), changed)
        }
        for (const result of blocks.filter(b => b.type === 'tool_result')) {
          if (open.delete(result.tool_use_id)) {
            const n = DISPATCHED_RE.exec(textOf(result.content))?.[1]
            const script = scripts.get(result.tool_use_id)
            if (n === undefined) {
              script.done = true
              if (result.is_error === true) {
                script.errored = true
                script.error = errorOf(textOf(result.content), { first: true })
              }
              claimNext(result.tool_use_id)
            } else {
              evals.set(n, result.tool_use_id)
              seenEnds.delete(n)
            }
            changed.add(result.tool_use_id)
          }
        }
      }

      return { scripts: [...changed].map(id => [id, scripts.get(id)]), owned }
    },
  }
}
