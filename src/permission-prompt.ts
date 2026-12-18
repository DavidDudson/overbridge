// A routed permission prompt: Claude's PermissionRequest hook for a workspace agent. With `request.prompts` on, the prompt becomes a
// `permission` request in the @requests inbox and this process waits for the user's answer. Allowed: the tool call goes ahead once.
// Declined, or unanswered after `request.prompt-timeout-seconds`: the call is refused with a message telling the agent to carry on
// with other work, so an unattended run does not stall on the prompt. Off, or when nothing can be stored, it prints nothing and
// Claude shows its own prompt as before.
import { type JsonObject, stringField } from "./json";
import { currentWorkspace, envVar, metaDir } from "./paths";
import { loadRootLayers, type RequestConfig } from "./project-config";
import { readOrigin } from "./request-origin";
import { ARGV_ITEM_MAX } from "./request-policy";
import { audit, createRequest, effectiveStatus, HOUR_MS, PERMISSION_KIND, readRequest, type RequestRecord, Status } from "./request-store";

export interface PermissionInput {
  tool_name?: string;
  tool_input?: JsonObject;
  cwd?: string;
  agent_cwd?: string;
}

export type Answer = "allowed" | "declined" | "timeout" | "gone" | "too-long";

export const DECLINED_MESSAGE = "The user declined this permission prompt. Do not retry it: carry on with other work that needs no permission, and note what was skipped in your report.";

export const TIMEOUT_MESSAGE = "Nobody answered this permission prompt in time, so it was skipped (declined). Do not retry it: carry on with other work that needs no permission, and note what was skipped in your report.";

export const TOO_LONG_MESSAGE = "This permission prompt was declined because the call is too long to show for approval. Do not retry it as it is: split it into smaller calls, or carry on with other work, and note what was skipped in your report.";

/** Tools whose prompt is a question for the user, not a permission: Claude shows these itself, since declining would stop the agent from asking or getting a plan approved. */
export const SELF_PROMPTING: readonly string[] = ["AskUserQuestion", "ExitPlanMode"];

const clean = (s: string): string => s.replace(/\0/g, "");

const summaryOf = (input: PermissionInput): string => {
  const args: JsonObject = input.tool_input ?? {};

  return clean(stringField(args, "command") ?? JSON.stringify(args));
};

/** Whether the call's input is more than the inbox can show: approving a cut-off summary would allow the unseen rest. */
export const tooLong = (input: PermissionInput): boolean => summaryOf(input).length > ARGV_ITEM_MAX || clean(input.tool_name ?? "").length > ARGV_ITEM_MAX;

/** The tool name and a summary of its input, as the argv the inbox shows: a Bash call shows its command, any other tool its input as JSON. */
export function promptArgv(input: PermissionInput): string[] {
  const tool = clean(input.tool_name ?? "").replace(/^-+/, "").trim() || "unknown-tool";

  return [tool, summaryOf(input)];
}

/** What Claude's PermissionRequest hook reads from stdout. */
export function promptOutput(answer: Answer): string {
  const messages: Record<Exclude<Answer, "allowed">, string> = { declined: DECLINED_MESSAGE, timeout: TIMEOUT_MESSAGE, gone: TIMEOUT_MESSAGE, "too-long": TOO_LONG_MESSAGE };
  const decision = answer === "allowed" ? { behavior: "allow" } : { behavior: "deny", message: messages[answer] };

  return JSON.stringify({ hookSpecificOutput: { hookEventName: "PermissionRequest", decision } });
}

export interface WaitDeps {
  read: () => RequestRecord | undefined;
  now: () => number;
  sleep: (ms: number) => Promise<void>;
}

export const POLL_MS = 500;

/** Wait for the stored prompt to be decided, until it expires. A request that vanished or no longer verifies reads as gone and is declined. */
export async function waitForAnswer(deps: WaitDeps): Promise<Answer> {
  for (;;) {
    const rec = deps.read();

    if (!rec) return "gone";
    const status = effectiveStatus(rec, deps.now());

    if (status === Status.Done) return "allowed";

    if (status === Status.Pending) {
      await deps.sleep(POLL_MS);
      continue;
    }

    return status === Status.Expired ? "timeout" : "declined";
  }
}

/** The workspace a prompt belongs to: the agent's own, or none for an orchestration tab or a call outside any workspace. */
const workspaceOf = (input: PermissionInput): string | undefined => envVar("NAME") || currentWorkspace(input.agent_cwd ?? input.cwd ?? process.cwd());

/** Store `input` as a permission request, wait for the user's answer and print it for the hook. */
async function askUser(config: RequestConfig, input: PermissionInput, ws: string): Promise<number> {
  const meta = metaDir();
  const origin = readOrigin(meta, ws);
  const taint = origin ? origin.taint : ["no hook record of this turn, so it is treated as tainted"];
  const timeoutMs = config.promptTimeoutSeconds * 1000;
  const limits = { maxPending: config.maxPending, expiryMs: timeoutMs, maxPerHour: config.maxPerHour, grantMs: config.grantHours * HOUR_MS };
  const cwd = input.agent_cwd ?? input.cwd ?? process.cwd();
  const made = createRequest(meta, { argv: promptArgv(input), cwd, ws, session: origin?.session, turn: origin?.turn, why: "", tainted: taint.length > 0, taint, timeoutMs, kind: PERMISSION_KIND }, limits);

  if (!made.ok) return 0;
  const id = made.record.id;
  const answer = await waitForAnswer({ read: () => readRequest(meta, id), now: Date.now, sleep: (ms) => Bun.sleep(ms) });

  if (answer === "timeout") audit(meta, "prompt-timeout", made.record);
  console.log(promptOutput(answer));

  return 0;
}

export async function permissionGateMain(config: RequestConfig = loadRootLayers().request): Promise<number> {
  try {
    if (!config.enabled || !config.prompts) return 0;
    const input: PermissionInput = JSON.parse(await Bun.stdin.text());
    const ws = workspaceOf(input);

    if (!ws || SELF_PROMPTING.includes(input.tool_name ?? "")) return 0;

    if (tooLong(input)) {
      console.log(promptOutput("too-long"));

      return 0;
    }

    return await askUser(config, input, ws);
  } catch {
    // any failure leaves Claude's own prompt in place
    return 0;
  }
}
