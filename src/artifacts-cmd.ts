import { readFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { type Artifact, ORCHESTRATOR, artifactText, findArtifact, isArtifactKind, REGISTERABLE, registerArtifact, scanArtifacts, ARTIFACT_KINDS } from "./artifacts";
import { ago, renderMarkdown } from "./artifacts-view";
import { requireWs } from "./commands";
import { currentWorkspace, NAME_RE } from "./paths";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge artifacts ls [--ws name | --all] [--kind k] [--json]
       overbridge artifacts view <id> [--ws name] [--raw]
       overbridge artifacts add --kind ${REGISTERABLE.join("|")} [--title text] [--ws name] [file|-]
       overbridge artifacts viewer [--ws name | --all] [--id id]
kinds: ${ARTIFACT_KINDS.join(", ")}`;

const plain = (s: string) => Bun.stripANSI(s);

/** `ws` when it is a workspace name or the orchestrator, so a `--ws ../..` never reaches the file system. */
function checkedWs(ws: string | undefined): string | undefined {
  if (ws !== undefined && ws !== ORCHESTRATOR && !NAME_RE.test(ws)) throw new OverbridgeError(`not a workspace name: ${ws}`);

  return ws;
}

/** The workspaces a listing covers: `--ws`, `--all`, else the current workspace, else all. */
function scope(ws: string | undefined, all: boolean | undefined): string | undefined {
  if (all) return undefined;

  return checkedWs(ws ?? currentWorkspace());
}

/** `ls` as text rows: id, age, kind, source, title. */
export function lsLines(list: readonly Artifact[], withWs: boolean, now = Date.now()): string[] {
  return list.map((a) => [withWs ? `${a.ws}:${a.id}` : a.id, ago(a.at, now).padStart(4), a.kind.padEnd(9), a.source.padEnd(10), a.title].join("  "));
}

interface Flags {
  ws?: string;
  all?: boolean;
  kind?: string;
  json?: boolean;
  raw?: boolean;
  title?: string;
  id?: string;
}

function artifactsLs(values: Flags): number {
  const where = scope(values.ws, values.all);
  const list = scanArtifacts(where).filter((a) => values.kind === undefined || a.kind === values.kind);

  if (values.json) console.log(JSON.stringify(list.map(({ body: _body, ...a }) => a)));
  else if (list.length === 0) console.error("no artifacts");
  else console.log(lsLines(list, where === undefined).join("\n"));

  return 0;
}

function artifactsView(ref: string, values: Flags): number {
  const colon = ref.indexOf(":");
  const where = checkedWs(values.ws ?? (colon >= 0 ? ref.slice(0, colon) : currentWorkspace()));
  const all = scanArtifacts(undefined);
  const found = findArtifact(ref, all.filter((a) => a.ws === where)) ?? (where === undefined || values.ws === undefined ? findArtifact(ref, all) : undefined);

  if (!found) throw new OverbridgeError(`no artifact ${ref}; run overbridge artifacts ls`);
  const text = artifactText(found);

  if (values.raw) process.stdout.write(text.endsWith("\n") ? text : `${text}\n`);
  else {
    const lines = renderMarkdown(text, Math.min(process.stdout.columns ?? 100, 110));
    console.log((process.stdout.isTTY ? lines : lines.map(plain)).join("\n"));
  }

  return 0;
}

function artifactsAdd(source: string | undefined, values: Flags): number {
  const kind = values.kind;

  if (kind === undefined || !isArtifactKind(kind) || !REGISTERABLE.includes(kind)) throw new OverbridgeError(`add needs --kind ${REGISTERABLE.join("|")}\n${USAGE}`);
  const ws = requireWs(values.ws);
  const text = readFileSync((source ?? "-") === "-" ? 0 : source!, "utf8");

  if (!text.trim()) throw new OverbridgeError("nothing to register: the content is empty");
  console.log(registerArtifact(ws, { kind, title: values.title ?? "", text }));

  return 0;
}

async function artifactsViewerCmd(values: Flags): Promise<number> {
  const { artifactsViewer } = await import("./artifacts-viewer-run");
  await artifactsViewer(values.all ? undefined : (values.ws ?? currentWorkspace()), values.id);

  return 0;
}

/** `overbridge artifacts`: list, view and register what a workspace wrote for the user. Resolves the exit code. */
export async function artifactsCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { ws: { type: "string" }, all: { type: "boolean" }, kind: { type: "string" }, json: { type: "boolean" }, raw: { type: "boolean" }, title: { type: "string" }, id: { type: "string" } },
    allowPositionals: true,
    strict: true,
  });

  if (values.kind !== undefined && !isArtifactKind(values.kind)) throw new OverbridgeError(`unknown kind ${values.kind}\n${USAGE}`);
  const n = positionals.length;

  if (sub === "ls" && n === 0) return artifactsLs(values);

  // the length checks guarantee the positional
  if (sub === "view" && n === 1) return artifactsView(positionals[0]!, values);

  if (sub === "add" && n <= 1) return artifactsAdd(positionals[0], values);

  if (sub === "viewer" && n === 0) return artifactsViewerCmd(values);

  throw new OverbridgeError(USAGE);
}
