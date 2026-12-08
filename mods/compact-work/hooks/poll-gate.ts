import { type Input, ToolName } from './summary'

/** Polling a turn may do before the user has said it can go on. */
export const POLL_BUDGET_MS = 60_000

/** How long one call to the polling budget is known to wait before it runs. */
export type PollPlan = {
  isPolling: boolean
  /** The longest single sleep the call names, or 0 when it names none it can read. */
  plannedMs: number
}

/** Polling done in the current turn, and whether the user has agreed to more. */
export type PollGate = {
  waitedMs: number
  isGranted: boolean
}

export const emptyGate = (): PollGate => ({ waitedMs: 0, isGranted: false })

const UNIT_MS: Readonly<Record<string, number>> = { '': 1000, s: 1000, m: 60_000, h: 3_600_000, d: 86_400_000 }

const SHELL_SLEEP_RE = /\bsleep\s+(\d+(?:\.\d+)?)([smhd]?)\b/g
const SCRIPT_SLEEP_RE = /\bsleep\(\s*([\d_]+)\s*\)/g
const SCRIPT_POLL_RE = /\b(?:sleep\(|setInterval\(|setTimeout\()/

const shellSleepsMs = (command: string): number[] =>
  [...command.matchAll(SHELL_SLEEP_RE)].map(m => Number(m[1]) * (UNIT_MS[m[2] ?? ''] ?? 1000))

const scriptSleepsMs = (code: string): number[] => [...code.matchAll(SCRIPT_SLEEP_RE)].map(m => Number(m[1]!.replaceAll('_', '')))

const longest = (values: readonly number[]): number => values.reduce((max, v) => Math.max(max, v), 0)

/** Whether a call polls (Code Mode's Poll, a shell sleep, a script that sleeps or sets a timer), and how long it says it waits. */
export const pollPlanOf = (tool: string, input: Input): PollPlan => {
  if (tool === ToolName.Poll) {
    return { isPolling: true, plannedMs: 0 }
  }
  if (tool === ToolName.Bash && typeof input.command === 'string') {
    const sleeps = shellSleepsMs(input.command)
    return { isPolling: sleeps.length > 0, plannedMs: longest(sleeps) }
  }
  if (tool === ToolName.Repl && typeof input.code === 'string') {
    return { isPolling: SCRIPT_POLL_RE.test(input.code), plannedMs: longest(scriptSleepsMs(input.code)) }
  }
  return { isPolling: false, plannedMs: 0 }
}

const seconds = (ms: number): string => `${Math.round(ms / 1000)}s`

/** The refusal for a call that would take the turn's polling past the budget, or undefined to let it run. */
export const pollDenial = (gate: PollGate, plan: PollPlan): string | undefined => {
  if (!plan.isPolling || gate.isGranted || gate.waitedMs + plan.plannedMs <= POLL_BUDGET_MS) {
    return undefined
  }
  const spent = gate.waitedMs > 0 ? `This turn has polled for ${seconds(gate.waitedMs)} already` : 'This call would poll'
  const planned = plan.plannedMs > 0 ? `, and this call would wait ${seconds(plan.plannedMs)} more` : ''
  return [
    `compact-work: ${spent}${planned}, past the ${seconds(POLL_BUDGET_MS)} limit.`,
    'Ask the user with AskUserQuestion before polling any longer: say what you are waiting for, why, and for how long.',
    'Poll again only after they agree, or end the turn and let the result arrive on its own.',
  ].join(' ')
}

/** The gate after a polling call that ran for `elapsedMs`. */
export const afterPoll = (gate: PollGate, elapsedMs: number): PollGate => ({ ...gate, waitedMs: gate.waitedMs + Math.max(0, elapsedMs) })

/** The gate once the user has answered an AskUserQuestion: polling may go on for the rest of the turn. */
export const granted = (gate: PollGate): PollGate => ({ ...gate, isGranted: true })
