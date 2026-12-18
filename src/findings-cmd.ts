import { parseArgs } from "node:util";
import { currentWorkspace } from "./paths";
import { threadFindings } from "./findings";
import { findingsStore } from "./findings-store";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge findings ingest [<repo>] [--pr <n>] [--fresh]`;

const workspace = (): string => currentWorkspace() ?? fail("findings runs in a workspace");

function fail(msg: string): never {
  throw new OverbridgeError(msg);
}

/** Record each bot-opened review thread of the PR as a finding; resolve-feedback runs it before it replies or resolves. */
async function ingest(repo: string | undefined, pr: string | undefined, fresh: boolean): Promise<string> {
  const ws = workspace();
  const { prChecksTarget } = await import("./commands");
  const target = prChecksTarget(repo, pr);
  const { contextFor } = await import("./pr-context-run");
  const reply = await contextFor(target.slug, target.pr, fresh);

  if (!reply.ok) return fail(`no PR context for ${target.slug}#${target.pr}: ${reply.reason}`);
  const name = target.slug.split("/")[1] ?? target.slug;
  const found = threadFindings(reply.bundle.threads, { ws, repo: name, pr: target.pr }, Date.now());
  findingsStore().append(ws, found);

  return JSON.stringify({ recorded: found.length, pr: target.pr, findings: found.map((f) => ({ id: f.id, thread: f.thread, source: f.source, file: f.file, line: f.line, severity: f.severity, summary: f.summary })) });
}

/** `overbridge findings`: only `ingest` is left here; the other subcommands are the Rust `findings_*` tools. Resolves the exit code. */
export async function findingsCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { pr: { type: "string" }, fresh: { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  if (sub === "ingest" && positionals.length <= 1) {
    console.log(await ingest(positionals[0], values.pr, values.fresh === true));

    return 0;
  }

  return fail(USAGE);
}
