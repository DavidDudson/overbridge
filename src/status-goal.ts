import { bashLabel, commandGroup } from "./history";
import { isWatchPrompt } from "./watch-turn";

/**
 * What a card's status line says the agent is after (`goal`) and is doing right now (`action`). Pure and light: the agent
 * hook calls it on every prompt and tool call, so it imports only `history.ts` and `watch-turn.ts`.
 */

/** The goal labels. A goal replaces the stage section on the card: it says why the agent is working, not just where in the lifecycle. */
export const Goal = {
  Feedback: "resolving feedback",
  Conflicts: "resolving conflicts",
  Ci: "fixing CI",
  Review: "reviewing",
  Ship: "shipping",
} as const;

export type Goal = (typeof Goal)[keyof typeof Goal];

/** Slash commands (with or without a `plugin:` prefix) and the goal each one states. */
const COMMAND_GOAL: ReadonlyMap<string, Goal> = new Map([
  ["resolve-feedback", Goal.Feedback],
  ["merge-main", Goal.Conflicts],
  ["ship-pr", Goal.Ship],
  ["mob-review", Goal.Review],
  ["review-pr", Goal.Review],
]);

const SLASH = /^\s*\/(?:[\w-]+:)?([\w-]+)/;
const COMMAND_TAG = /<command-name>\s*\/(?:[\w-]+:)?([\w-]+)/;

/**
 * The goal a prompt states: a slash command (`/resolve-feedback`, `/merge-main`, `/ship-pr`, `/mob-review`) first, since the watch's
 * feedback and conflict tasks are those commands; else a watch task that is neither, which is failed CI. Undefined for any other prompt.
 */
export function goalOf(prompt: string | undefined): Goal | undefined {
  if (prompt === undefined) return undefined;
  const command = SLASH.exec(prompt)?.[1] ?? COMMAND_TAG.exec(prompt)?.[1];
  const byCommand = command === undefined ? undefined : COMMAND_GOAL.get(command);

  return byCommand ?? (isWatchPrompt(prompt) ? Goal.Ci : undefined);
}

/** The most an action label is allowed to be (it is written to the state file and read back through `TOOL_NAME`). */
const ACTION_MAX = 40;

const safe = (text: string): string => text.replace(/[^\w.-]+/g, "-").replace(/^-+|-+$/g, "");

/** The command a `overbridge check <repo> -- <command>` runs, as its group (`lint`, `test`, `tsc`). */
function checkName(command: string): string {
  const at = command.indexOf(" -- ");
  const rest = at < 0 ? "" : command.slice(at + 4);

  return safe(rest ? commandGroup(rest) : "queue");
}

/** What a tool call is, for the status line: the tool's name, with a Bash call as its program or check, and a Skill as its skill. Undefined when it has no usable name. */
export function actionOf(tool: string | undefined, input: { command?: string | undefined; skill?: string | undefined; isCheck?: boolean } = {}): string | undefined {
  if (tool === undefined) return undefined;

  if (tool === "Bash") {
    const command = input.command;

    if (command === undefined) return "Bash";

    if (input.isCheck) return `checking:${checkName(command)}`.slice(0, ACTION_MAX);
    const program = safe(bashLabel(command).split(" ")[0] ?? "");

    return program ? `Bash:${program}`.slice(0, ACTION_MAX) : "Bash";
  }

  if (tool === "Skill" && input.skill !== undefined && safe(input.skill)) return `Skill:${safe(input.skill)}`.slice(0, ACTION_MAX);

  if (tool.startsWith("mcp__")) return `mcp:${safe(tool.split("__").pop() ?? "")}`.slice(0, ACTION_MAX);
  const name = safe(tool);

  return name ? name.slice(0, ACTION_MAX) : undefined;
}
