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

// eslint-disable-next-line no-control-regex -- stripping colour codes is the point
const plain = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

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

  if (sub === "ls" && positionals.length === 0) {
    const where = scope(values.ws, values.all);
    const list = scanArtifacts(where).filter((a) => values.kind === undefined || a.kind === values.kind);

    if (values.json) console.log(JSON.stringify(list.map(({ body: _body, ...a }) => a)));
    else if (list.length === 0) console.error("no artifacts");
    else console.log(lsLines(list, where === undefined).join("\n"));

    return 0;
  }

  if (sub === "view" && positionals.length === 1) {
    // the branch above guarantees one positional
    const ref = positionals[0]!;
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

  if (sub === "add" && positionals.length <= 1) {
    const kind = values.kind;

    if (kind === undefined || !isArtifactKind(kind) || !REGISTERABLE.includes(kind)) throw new OverbridgeError(`add needs --kind ${REGISTERABLE.join("|")}\n${USAGE}`);
    const ws = requireWs(values.ws);
    const source = positionals[0] ?? "-";
    const text = readFileSync(source === "-" ? 0 : source, "utf8");

    if (!text.trim()) throw new OverbridgeError("nothing to register: the content is empty");
    console.log(registerArtifact(ws, kind, values.title ?? "", text));

    return 0;
  }

  if (sub === "viewer" && positionals.length === 0) {
    const { artifactsViewer } = await import("./artifacts-viewer-run");
    await artifactsViewer(values.all ? undefined : (values.ws ?? currentWorkspace()), values.id);

    return 0;
  }

  throw new OverbridgeError(USAGE);
}
