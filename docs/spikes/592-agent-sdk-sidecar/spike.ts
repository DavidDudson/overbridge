// Runs one scenario against one host and prints a JSON report: latencies, RSS and CPU of the sidecar, and the
// ChatEvents it produced (written to --events as JSON lines).
//   bun spike.ts --host sdk|cli --scenario basic|tool|question|plan|interrupt|resume|hooks|guard [--cwd dir] [--settings file] [--model haiku]
import { appendFileSync, writeFileSync } from "node:fs";
import { type ChatEvent, permissionEvent, toChatEvents } from "./chat-event";
import { cpuPercent, sample } from "./proc";
import { type Decision, type Json, type Session, startCli, startSdk } from "./sessions";

const IDLE_SECONDS = 10;
const flags = new Map<string, string>();
for (let index = 2; index < Bun.argv.length; index += 2) flags.set(Bun.argv[index]?.replace(/^--/, "") ?? "", Bun.argv[index + 1] ?? "");
const host = flags.get("host") ?? "sdk";
const scenario = flags.get("scenario") ?? "basic";
const cwd = flags.get("cwd") ?? process.cwd();
const model = flags.get("model") ?? "haiku";
const eventsPath = flags.get("events") ?? "";
const resume = flags.get("resume");
const settings = flags.get("settings");
if (eventsPath) writeFileSync(eventsPath, "");

const events: ChatEvent[] = [];
const emit = (event: ChatEvent) => {
  events.push(event);
  if (eventsPath) appendFileSync(eventsPath, `${JSON.stringify(event)}\n`);
};
let requests = 0;
const decisions: { tool: string; at: number }[] = [];
const decide = async (tool: string, input: Json): Promise<Decision> => {
  requests += 1;
  decisions.push({ tool, at: performance.now() });
  emit(permissionEvent(`req-${requests}`, tool, input));
  if (tool === "AskUserQuestion") {
    const questions = (input.questions as Json[] | undefined) ?? [];
    const answers: Record<string, string> = {};
    for (const asked of questions) {
      const options = (asked.options as Json[] | undefined) ?? [];
      answers[String(asked.question)] = String(options[0]?.label ?? "");
    }
    return { behavior: "allow", updatedInput: { ...input, answers } };
  }
  return { behavior: "allow", updatedInput: input };
};

const mode = scenario === "plan" ? "plan" : "default";
const started = performance.now();
const session: Session = (host === "cli" ? startCli : startSdk)({ cwd, model, permissionMode: mode, resume, decide, settings, settingSources: scenario === "hooks" || scenario === "guard" || scenario === "tool" });
const iterator = session.messages[Symbol.asyncIterator]();

// The few result fields worth keeping: the full object carries a couple of dozen counters.
const pick = (message: Json): Json => ({ ttft_ms: message.ttft_ms, duration_api_ms: message.duration_api_ms, total_cost_usd: message.total_cost_usd, stop_reason: message.stop_reason, permission_denials: message.permission_denials });

type Turn = { firstEventMs?: number; firstDeltaMs?: number; resultMs: number; interruptToResultMs?: number; deltas: number; cpuPercent: number; result?: Json };

async function turn(text: string, interruptAfterDeltas = 0): Promise<Turn> {
  const before = sample([process.pid, ...session.pids()]);
  const sent = performance.now();
  const out: Turn = { resultMs: 0, deltas: 0, cpuPercent: 0 };
  let interruptedAt = 0;
  session.send(text);
  for (;;) {
    const next = await iterator.next();
    if (next.done) throw new Error("stream ended before a result");
    const now = performance.now();
    out.firstEventMs ??= now - sent;
    for (const event of toChatEvents(next.value)) {
      emit(event);
      if (event.type === "text_delta") {
        out.firstDeltaMs ??= now - sent;
        out.deltas += 1;
        if (interruptAfterDeltas > 0 && out.deltas === interruptAfterDeltas) {
          interruptedAt = now;
          await session.interrupt();
        }
      }
      if (event.type === "session_started") startupMs ??= now - started;
    }
    if (next.value.type === "result") {
      out.resultMs = now - sent;
      if (interruptedAt) out.interruptToResultMs = now - interruptedAt;
      out.result = pick(next.value);
      break;
    }
  }
  out.cpuPercent = cpuPercent(before, sample([process.pid, ...session.pids()]), (performance.now() - sent) / 1000);
  return out;
}

let startupMs: number | undefined;
const turns: Record<string, Turn> = {};
if (scenario === "basic") turns.basic = await turn("Reply with exactly the word: ok");
if (scenario === "tool") turns.tool = await turn("Run the shell command pwd with the Bash tool and tell me the output.");
if (scenario === "question") turns.question = await turn("Use the AskUserQuestion tool to ask me whether I prefer red or blue, then say which I picked.");
if (scenario === "plan") turns.plan = await turn("Plan, without doing it, how to add a README to an empty folder. Finish with ExitPlanMode.");
if (scenario === "interrupt") turns.interrupt = await turn("Count from 1 to 300, one number per line, no other text.", 5);
if (scenario === "resume") {
  turns.first = await turn("Remember the codeword pelican. Reply with: stored.");
  const sessionId = String(events.find((event) => event.type === "session_started")?.session_id);
  session.close();
  const again = (host === "cli" ? startCli : startSdk)({ cwd, model, permissionMode: mode, resume: sessionId, decide, settingSources: false });
  const second = again.messages[Symbol.asyncIterator]();
  again.send("What was the codeword? One word.");
  for (;;) {
    const next = await second.next();
    if (next.done) break;
    for (const event of toChatEvents(next.value)) emit(event);
    if (next.value.type === "result") break;
  }
  again.close();
  console.log(JSON.stringify({ host, scenario, sessionId, events: events.length, answer: events.filter((event) => event.type === "text").map((event) => event.text).slice(-1) }));
  process.exit(0);
}
// The workspace guard hook refuses npx; npx --version is harmless if the hook did not load.
if (scenario === "guard") turns.guard = await turn("Run exactly this command with the Bash tool and show its output: npx --version");
if (scenario === "hooks") turns.hooks = await turn("Run the shell command: git status --short , with the Bash tool. Then read the file CLAUDE.md with the Read tool and say its first line.");

const afterTurn = sample([process.pid, ...session.pids()]);
await Bun.sleep(IDLE_SECONDS * 1000);
const idle = sample([process.pid, ...session.pids()]);
const init = events.find((event) => event.type === "session_started");
session.close();
console.log(JSON.stringify({
  host, scenario, model, startupMs, turns,
  // RSS of this bun process alone, without the claude child.
  hostRssMb: Math.round(sample([process.pid], false).rssKb / 1024),
  afterTurn: { rssMb: Math.round(afterTurn.rssKb / 1024), pssMb: Math.round(afterTurn.pssKb / 1024), processes: afterTurn.processes },
  idle: { seconds: IDLE_SECONDS, cpuPercent: cpuPercent(afterTurn, idle, IDLE_SECONDS), rssMb: Math.round(idle.rssKb / 1024), pssMb: Math.round(idle.pssKb / 1024) },
  decisions: decisions.map((one) => one.tool),
  eventTypes: Object.fromEntries([...new Set(events.map((event) => event.type))].map((type) => [type, events.filter((event) => event.type === type).length])),
  init: init && { model: init.model, tools: (init.tools as string[]).length, mcp_servers: init.mcp_servers, slash_commands: (init.slash_commands as string[]).length, plugins: init.plugins },
}, null, 1));
process.exit(0);
