// `overbridge guard apply|reject`: the user's half of rule-change proposals (`propose`, `draft`, `ls` and `show` are the `guard_*` tools of `crates/ob-guardprop`). Only the user applies or rejects,
// from a terminal outside an agent, after reading the diff. Over injectable deps.
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentModsRefusal, ancestorNames } from "./mods";
import { metaDir, ORCHESTRATION_ENV, realPath, root } from "./paths";
import { parseYaml, rootConfigPath, rootLayersFrom } from "./project-config";
import { listProposals, type PatchDeps, plainText, type Proposal, ProposalStatus, readProposal, tryPatch, writeProposal } from "./proposal";
import { isOrchestrationTab } from "./orchestration";
import { boundWorkspace, isAdminWorkspace } from "./request-cmd";
import { ageText } from "./request-view";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge guard apply <id> | reject <id>`;

export interface GuardDeps {
  meta: string;
  /** The root config.yml. */
  configFile: string;
  now: () => number;
  /** The workspace this process is bound to, if any. */
  ws?: string;
  /** Whether that workspace is an admin workspace. */
  admin: boolean;
  underAgent: boolean;
  interactive: boolean;
  confirm: (question: string) => boolean;
  readFile: (path: string) => string;
  patch: PatchDeps;
}

export interface Reply {
  code: number;
  text: string;
}

const reply = (code: number, ...lines: string[]): Reply => ({ code, text: lines.join("\n") });

type Found = { proposal: Proposal } | { problem: string };

function find(d: GuardDeps, prefix: string | undefined): Found {
  if (!prefix) return { problem: USAGE };
  const hits = listProposals(d.meta).filter((p) => p.id.startsWith(prefix));

  if (hits.length === 0) return { problem: `no proposal starts with ${prefix}` };

  return hits.length > 1 ? { problem: `${prefix} matches ${hits.length} proposals: give more of the id` } : { proposal: hits[0]! };
}

/** The proposal as the user reads it: the agent's words labelled and escaped, then the diff the patch makes. */
function describe(p: Proposal, shown: string | undefined, now: number): string[] {
  return [
    `proposal   ${p.id}`,
    `from       ${plainText(p.ws)}, ${ageText(now - p.createdAt)} ago`,
    `status     ${p.status}${p.draftedBy ? `, patch drafted by ${plainText(p.draftedBy)}` : ""}`,
    "reason (written by the agent, not verified):",
    ...plainText(p.why).split("\n").map((l) => `  ${l}`),
    ...(shown === undefined ? ["no patch yet: an admin workspace drafts it with `overbridge guard draft`"] : ["diff of the root config.yml this makes:", ...plainText(shown).split("\n")]),
  ];
}

export async function guardCommand(args: readonly string[], d: GuardDeps): Promise<Reply> {
  const [sub, ...rest] = args;

  if (sub === "apply" || sub === "reject") return decide(sub, rest, d, d.now());

  return reply(1, USAGE);
}

/** The diff the stored patch makes now, or the reason it no longer does. */
function shownDiff(d: GuardDeps, p: Proposal): string | undefined {
  if (p.patch === undefined) return undefined;
  const out = tryPatch(d.readFile(d.configFile), p.patch, d.patch);

  return out.ok ? out.diff : `(this patch no longer applies: ${out.reason})`;
}

async function decide(sub: "apply" | "reject", rest: readonly string[], d: GuardDeps, now: number): Promise<Reply> {
  if (d.underAgent || d.admin) return reply(77, `overbridge guard ${sub}: applying and rejecting rule changes is the user's: run it from a terminal outside Claude, in no admin workspace`);
  const hit = find(d, rest[0]);

  if ("problem" in hit) return reply(1, hit.problem);
  const found = hit.proposal;


  if (found.status === ProposalStatus.Applied || found.status === ProposalStatus.Rejected) return reply(1, `proposal ${found.id.slice(0, 8)} is already ${found.status}`);

  if (!d.interactive) return reply(1, `overbridge guard ${sub}: it needs a terminal to confirm`);

  if (sub === "reject") {
    if (!d.confirm([...describe(found, shownDiff(d, found), now), "", "Reject this proposal? [y/N] "].join("\n"))) return reply(1, "not confirmed: nothing changed");
    writeProposal(d.meta, { ...found, status: ProposalStatus.Rejected, decidedAt: now });

    return reply(0, `rejected ${found.id.slice(0, 8)}`);
  }

  if (found.patch === undefined) return reply(1, "that proposal has no patch yet: an admin workspace drafts it with `overbridge guard draft`");
  const before = d.readFile(d.configFile);
  const out = tryPatch(before, found.patch, d.patch);

  if (!out.ok) return reply(1, `overbridge guard apply: ${out.reason}`);

  if (!out.diff.trim()) return reply(1, "overbridge guard apply: there is no diff to show, so nothing was changed");

  if (!d.confirm([...describe(found, out.diff, now), "", "Write this change to the root config.yml? [y/N] "].join("\n"))) return reply(1, "not confirmed: nothing changed");

  // the file must still be what the diff was drawn against
  if (d.readFile(d.configFile) !== before) return reply(1, "overbridge guard apply: the root config.yml changed while you were reading: run apply again");
  mkdirSync(join(d.meta, "proposals"), { recursive: true, mode: 0o700 });
  writeFileSync(join(d.meta, "proposals", `${found.id}.before.yml`), before, { mode: 0o600 });
  const target = realpathSync(d.configFile);
  const tmp = `${target}.${process.pid}.tmp`;

  try {
    writeFileSync(tmp, out.text, { mode: 0o600 });
    chmodSync(tmp, 0o600);
    renameSync(tmp, target);
  } finally {
    rmSync(tmp, { force: true });
  }

  writeProposal(d.meta, { ...(readProposal(d.meta, found.id) ?? found), status: ProposalStatus.Applied, decidedAt: now });

  return reply(0, `applied ${found.id.slice(0, 8)}: the previous config.yml is in ${join(d.meta, "proposals", `${found.id}.before.yml`)}`);
}

/** The real patch tools: `git apply` on a scratch copy, the root config parser, and `git diff --no-index`. */
export function realPatchDeps(): PatchDeps {
  const scratch = (fn: (dir: string) => ReturnType<PatchDeps["apply"]>) => {
    const dir = mkdtempSync(join(tmpdir(), "guard-patch-"));

    try {
      return fn(dir);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  };

  return {
    apply: (current, patch) =>
      scratch((dir) => {
        writeFileSync(join(dir, "config.yml"), current);
        writeFileSync(join(dir, "change.patch"), patch.endsWith("\n") ? patch : `${patch}\n`);
        const run = Bun.spawnSync({ cmd: ["git", "apply", "--recount", "--unsafe-paths", "--directory", ".", "--whitespace=nowarn", "change.patch"], cwd: dir, stdout: "pipe", stderr: "pipe", env: { PATH: process.env.PATH ?? "", HOME: dir, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null" } });

        return run.exitCode === 0 ? { ok: true, text: readFileSync(join(dir, "config.yml"), "utf8") } : { ok: false, reason: run.stderr.toString().trim().split("\n")[0] ?? "git apply failed" };
      }),
    validate: (text) => {
      rootLayersFrom(parseYaml(text, "config.yml"), "config.yml");
    },
    diff: (before, after) => {
      const dir = mkdtempSync(join(tmpdir(), "guard-diff-"));

      try {
        writeFileSync(join(dir, "before"), before);
        writeFileSync(join(dir, "after"), after);
        const run = Bun.spawnSync({ cmd: ["git", "diff", "--no-index", "--no-color", "--no-ext-diff", "--", "before", "after"], cwd: dir, stdout: "pipe", stderr: "pipe", env: { PATH: process.env.PATH ?? "", HOME: dir, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null" } });

        // git diff --no-index exits 1 when the files differ; anything higher is a failure
        if (run.exitCode === null || run.exitCode > 1) throw new Error(run.stderr.toString().trim().split("\n")[0] || "git diff failed");
        const text = run.stdout.toString().split("\n").filter((l) => !l.startsWith("diff --git") && !l.startsWith("index ")).join("\n");

        if (!text.trim()) throw new Error("git diff printed nothing");

        return text;
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    },
  };
}

/**
 * Who is proposing: the bound workspace, else the orchestration tab, which runs in the root folder itself. A workspace
 * agent cannot stand in the root (its guard refuses that folder), so setting `OVERBRIDGE_TAB` elsewhere names no one.
 */
function proposerOf(cwd: string, rootDir: string, env: Record<string, string | undefined>, bound: (cwd: string) => string | undefined = boundWorkspace): string | undefined {
  const ws = bound(cwd);

  if (ws !== undefined) {
    return ws;
  }

  const tab = env[ORCHESTRATION_ENV];

  return tab && !env.OVERBRIDGE_NAME && cwd === rootDir && isOrchestrationTab(tab) ? tab : undefined;
}

/** Whether `ws` may draft any proposal: an admin workspace, never an orchestration tab. */
const adminOf = (ws: string | undefined, isAdmin: (ws: string) => boolean): boolean => ws !== undefined && !isOrchestrationTab(ws) && isAdmin(ws);

export function defaultGuardDeps(): GuardDeps {
  const ws = proposerOf(realPath(process.cwd()), realPath(root()), process.env);

  const deps: GuardDeps = {
    meta: metaDir(),
    configFile: rootConfigPath(),
    now: Date.now,
    admin: adminOf(ws, isAdminWorkspace),
    underAgent: agentModsRefusal(process.env, ancestorNames()) !== undefined || ancestorNames().includes("agy"),
    interactive: process.stdin.isTTY === true,
    confirm: (q) => (prompt(q) ?? "").trim().toLowerCase() === "y",
    readFile: (p) => readFileSync(p, "utf8"),
    patch: realPatchDeps(),
  };

  if (ws !== undefined) deps.ws = ws;

  return deps;
}

/** `overbridge guard <subcommand>`: prints the text and resolves the exit code. */
export async function guardSubcommand(args: readonly string[], d: GuardDeps = defaultGuardDeps()): Promise<number> {
  let out: Reply;

  try {
    out = await guardCommand(args, d);
  } catch (e) {
    throw new OverbridgeError(`overbridge guard: ${e instanceof Error ? e.message : String(e)}`);
  }

  if (out.text) (out.code === 0 ? console.log : console.error)(out.text);

  return out.code;
}
