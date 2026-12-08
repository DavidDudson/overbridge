import { type Input, ToolName } from './summary'

/** Polling the main loop may do between two user prompts before the user has agreed to more. */
export const POLL_BUDGET_MS = 60_000

/** How a polling call's time counts against the budget. */
export const PollCost = {
  /** Not a polling call. */
  None: 'none',
  /** Only the sleeps it names count, since the rest of its run is real work. */
  Sleeps: 'sleeps',
  /** Its whole run counts: a Poll, or a loop that sleeps until something changes. */
  Elapsed: 'elapsed',
} as const
export type PollCost = (typeof PollCost)[keyof typeof PollCost]

/** What a call's input says about polling before it runs. */
export type PollPlan = {
  cost: PollCost
  /** The sum of the sleeps the call names with a literal duration. */
  plannedMs: number
}

const SECOND_MS = 1000
const UNIT_MS: Readonly<Record<string, number>> = { '': SECOND_MS, s: SECOND_MS, m: 60 * SECOND_MS, h: 3600 * SECOND_MS, d: 86_400 * SECOND_MS }

const QUOTED_RE = /'[^']*'|"(?:[^"\\]|\\.)*"|`(?:[^`\\]|\\.)*`/g
const SHELL_SEPARATOR_RE = /&&|\|\||[;|&\n(){}]|\b(?:do|then|else)\b/
const SHELL_LOOP_RE = /\b(?:while|until|for)\b/
const SLEEP_ARG_RE = /^(\d+(?:\.\d+)?)([smhd]?)$/
const SCRIPT_SLEEP_RE = /\bsleep\(\s*([^)]*?)\s*\)/g
const SCRIPT_LITERAL_RE = /^[\d_]+$/
const SCRIPT_WAIT_RE = /\bsetInterval\(|\bwhile\s*\(|\bfor\s*\(/

/** Text with every quoted string emptied, so a word inside data (a commit message, a search pattern) is not read as code. */
const withoutQuoted = (text: string): string => text.replace(QUOTED_RE, "''")

const sleepArgMs = (arg: string): number => {
  const match = SLEEP_ARG_RE.exec(arg)
  return match ? Number(match[1]) * (UNIT_MS[match[2] ?? ''] ?? SECOND_MS) : 0
}

const sum = (values: readonly number[]): number => values.reduce((total, v) => total + v, 0)

/** The duration of each `sleep` run as a command (first word of a simple command), never one inside quotes or arguments. */
const shellSleepsMs = (command: string): number[] =>
  withoutQuoted(command)
    .split(SHELL_SEPARATOR_RE)
    .map(part => part.trim().split(/\s+/))
    .filter(([program]) => program === 'sleep')
    .map(([, ...args]) => sum(args.map(sleepArgMs)))

const shellPlan = (command: string): PollPlan => {
  const sleeps = shellSleepsMs(command)
  if (sleeps.length === 0) {
    return { cost: PollCost.None, plannedMs: 0 }
  }
  const isLoop = SHELL_LOOP_RE.test(withoutQuoted(command))
  return { cost: isLoop ? PollCost.Elapsed : PollCost.Sleeps, plannedMs: sum(sleeps) }
}

const scriptPlan = (code: string): PollPlan => {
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
export const pollPlanOf = (tool: string, input: Input): PollPlan => {
  if (tool === ToolName.Poll) {
    return { cost: PollCost.Elapsed, plannedMs: 0 }
  }
  if (tool === ToolName.Bash && typeof input.command === 'string') {
    return shellPlan(input.command)
  }
  if (tool === ToolName.Repl && typeof input.code === 'string') {
    return scriptPlan(input.code)
  }
  return { cost: PollCost.None, plannedMs: 0 }
}

const formatSeconds = (ms: number): string => `${Math.round(ms / SECOND_MS)}s`

const denialText = (waitedMs: number, plannedMs: number): string => {
  const spent = waitedMs > 0 ? `This request has polled for ${formatSeconds(waitedMs)} already` : 'This call would poll'
  const planned = plannedMs > 0 ? `, and this call would wait ${formatSeconds(plannedMs)} more` : ''
  return [
    `compact-work: ${spent}${planned}, past the ${formatSeconds(POLL_BUDGET_MS)} limit.`,
    'Ask the user with AskUserQuestion before polling any longer: say what you are waiting for, why, and for how long.',
    'Poll again only after they agree, or end the turn and let the result arrive on its own.',
  ].join(' ')
}

const WAIT_QUESTION_RE = /\b(?:wait|waiting|poll|polling|sleep)\b/i

const questionText = (input: Input): string =>
  (Array.isArray(input.questions) ? input.questions : []).map((q: Input) => String(q?.question ?? '')).join(' ')

/** The main loop's polling since the last user prompt, and the rule for when it must stop and ask. */
export type PollGate = {
  /** The refusal for a call that would take polling past the budget, or undefined to let it run. */
  denialFor(plan: PollPlan): string | undefined
  /** Counts a polling call that ran from `startedMs` to `endedMs`. Overlapping calls count their shared time once. */
  ran(plan: PollPlan, startedMs: number, endedMs: number): void
  /** An answered AskUserQuestion lifts the limit when it followed a refusal or asked about waiting. */
  answered(input: Input): void
  /** A user prompt starts a new budget. */
  reset(): void
  waitedMs(): number
}

export const createPollGate = (): PollGate => {
  const state = { waitedMs: 0, coveredUntilMs: 0, isGranted: false, isRefused: false }

  return {
    denialFor(plan) {
      if (plan.cost === PollCost.None || state.isGranted || state.waitedMs + plan.plannedMs <= POLL_BUDGET_MS) {
        return undefined
      }
      state.isRefused = true
      return denialText(state.waitedMs, plan.plannedMs)
    },
    ran(plan, startedMs, endedMs) {
      const elapsedMs = Math.max(0, endedMs - startedMs)
      if (plan.cost === PollCost.Sleeps) {
        state.waitedMs += Math.min(plan.plannedMs, elapsedMs)
      } else if (plan.cost === PollCost.Elapsed) {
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
