import { ToolName } from './summary.mjs'

/** Polling the main loop may do between two user prompts before the user has agreed to more. */
export const POLL_BUDGET_MS = 60_000

/** How a polling call's time counts against the budget. */
export const PollCost = {
  /** Not a polling call. */
  None: 'none',
  /** Only the sleeps it names count, since the rest of its run is real work. */
  Sleeps: 'sleeps',
  /** Its whole run counts: a loop that sleeps until something changes. */
  Elapsed: 'elapsed',
  /** A Poll: its whole run counts, unless it starts while a required wait is pending. */
  Poll: 'poll',
}

/** Calls whose wait needs no ask: any subagent, the CodeRabbit review, and the user deciding in the diff pane. */
const REQUIRED_WAIT_TOOLS = new Set([ToolName.Agent, 'mcp__overbridge__review_coderabbit', 'mcp__overbridge__propose_review'])

/** How long a launched background agent frees Polls when its end is never seen. */
export const AGENT_WAIT_MS = 30 * 60_000

/** What a call's input says about polling before it runs. */

const SECOND_MS = 1000
const UNIT_MS = { '': SECOND_MS, s: SECOND_MS, m: 60 * SECOND_MS, h: 3600 * SECOND_MS, d: 86_400 * SECOND_MS }

const QUOTED_RE = /'[^']*'|"(?:[^"\\]|\\.)*"|`(?:[^`\\]|\\.)*`/g
const SHELL_SEPARATOR_RE = /&&|\|\||[;|&\n(){}]|\b(?:do|then|else)\b/
const SHELL_LOOP_RE = /\b(?:while|until|for)\b/
const SLEEP_ARG_RE = /^(\d+(?:\.\d+)?)([smhd]?)$/
const SCRIPT_SLEEP_RE = /\bsleep\(\s*([^)]*?)\s*\)/g
const SCRIPT_LITERAL_RE = /^[\d_]+$/
const SCRIPT_WAIT_RE = /\bsetInterval\(|\bwhile\s*\(|\bfor\s*\(/

/** Text with every quoted string emptied, so a word inside data (a commit message, a search pattern) is not read as code. */
const withoutQuoted = (text) => text.replace(QUOTED_RE, "''")

const sleepArgMs = (arg) => {
  const match = SLEEP_ARG_RE.exec(arg)
  return match ? Number(match[1]) * (UNIT_MS[match[2] ?? ''] ?? SECOND_MS) : 0
}

const sum = (values) => values.reduce((total, v) => total + v, 0)

/** The duration of each `sleep` run as a command (first word of a simple command), never one inside quotes or arguments. */
const shellSleepsMs = (command) =>
  withoutQuoted(command)
    .split(SHELL_SEPARATOR_RE)
    .map(part => part.trim().split(/\s+/))
    .filter(([program]) => program === 'sleep')
    .map(([, ...args]) => sum(args.map(sleepArgMs)))

const shellPlan = (command) => {
  const sleeps = shellSleepsMs(command)
  if (sleeps.length === 0) {
    return { cost: PollCost.None, plannedMs: 0 }
  }
  const isLoop = SHELL_LOOP_RE.test(withoutQuoted(command))
  return { cost: isLoop ? PollCost.Elapsed : PollCost.Sleeps, plannedMs: sum(sleeps) }
}

const scriptPlan = (code) => {
  const bare = withoutQuoted(code)
  const args = [...bare.matchAll(SCRIPT_SLEEP_RE)].map(m => m[1] ?? '')
  const literalMs = args.filter(a => SCRIPT_LITERAL_RE.test(a)).map(a => Number(a.replaceAll('_', '')))
  const isWaitLoop = SCRIPT_WAIT_RE.test(bare) && (args.length > 0 || bare.includes('setInterval('))
  const hasOpenSleep = literalMs.length < args.length
  if (isWaitLoop || hasOpenSleep) {
    return { cost: PollCost.Elapsed, plannedMs: sum(literalMs) }
  }
  return { cost: literalMs.length > 0 ? PollCost.Sleeps : PollCost.None, plannedMs: sum(literalMs) }
}

/** Whether a call polls (Code Mode's Poll, a shell `sleep`, a script that sleeps or sets an interval) and how long it says it waits. */
export const pollPlanOf = (tool, input) => {
  if (tool === ToolName.Poll) {
    return { cost: PollCost.Poll, plannedMs: 0 }
  }
  if (tool === ToolName.Bash && typeof input.command === 'string') {
    return shellPlan(input.command)
  }
  if (tool === ToolName.Repl && typeof input.code === 'string') {
    return scriptPlan(input.code)
  }
  return { cost: PollCost.None, plannedMs: 0 }
}

const formatSeconds = (ms) => `${Math.round(ms / SECOND_MS)}s`

const denialText = (waitedMs, plannedMs) => {
  const spent = waitedMs > 0 ? `This request has polled for ${formatSeconds(waitedMs)} already` : 'This call would poll'
  const planned = plannedMs > 0 ? `, and this call would wait ${formatSeconds(plannedMs)} more` : ''
  return [
    `compact-work: ${spent}${planned}, past the ${formatSeconds(POLL_BUDGET_MS)} limit.`,
    'Ask the user with AskUserQuestion before polling any longer: say what you are waiting for, why, and for how long.',
    'Poll again only after they agree, or end the turn and let the result arrive on its own.',
  ].join(' ')
}

const WAIT_QUESTION_RE = /\b(?:wait|waiting|poll|polling|sleep)\b/i

const questionText = (input) =>
  (Array.isArray(input.questions) ? input.questions : []).map((q) => String(q?.question ?? '')).join(' ')

/** The main loop's polling since the last user prompt, and the rule for when it must stop and ask. */

export const createPollGate = () => {
  const state = { waitedMs: 0, coveredUntilMs: 0, isGranted: false, isRefused: false }

  /** Ids of required-wait calls in flight and of the background agents they launched. A user prompt leaves them: they still run. */
  const pending = new Map()
  const isWaiting = (nowMs) => [...pending.values()].some(untilMs => nowMs < untilMs)
  const isFree = (plan, nowMs) => plan.cost === PollCost.None || (plan.cost === PollCost.Poll && isWaiting(nowMs))

  return {
    isFree,
    callStarted(tool, callId) {
      if (REQUIRED_WAIT_TOOLS.has(tool)) {
        pending.set(callId, Infinity)
      }
    },
    callEnded(callId, result, nowMs) {
      pending.delete(callId)
      if (result?.status === 'async_launched' && typeof result.agentId === 'string') {
        pending.set(result.agentId, nowMs + AGENT_WAIT_MS)
      }
    },
    agentEnded(agentId) {
      pending.delete(agentId)
    },
    denialFor(plan, nowMs) {
      if (isFree(plan, nowMs) || state.isGranted || state.waitedMs + plan.plannedMs <= POLL_BUDGET_MS) {
        return undefined
      }
      state.isRefused = true
      return denialText(state.waitedMs, plan.plannedMs)
    },
    ran(plan, startedMs, endedMs) {
      const elapsedMs = Math.max(0, endedMs - startedMs)
      if (plan.cost === PollCost.Sleeps) {
        state.waitedMs += Math.min(plan.plannedMs, elapsedMs)
      } else if (plan.cost === PollCost.Elapsed || plan.cost === PollCost.Poll) {
        state.waitedMs += Math.max(0, endedMs - Math.max(startedMs, state.coveredUntilMs))
        state.coveredUntilMs = Math.max(state.coveredUntilMs, endedMs)
      }
    },
    answered(input) {
      if (state.isRefused || WAIT_QUESTION_RE.test(questionText(input))) {
        state.isGranted = true
      }
    },
    reset() {
      Object.assign(state, { waitedMs: 0, coveredUntilMs: 0, isGranted: false, isRefused: false })
    },
    waitedMs: () => state.waitedMs,
  }
}
