import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { realPath } from "../src/paths";
import { defaultRequestConfig, rootConfigPath } from "../src/project-config";
import { limitsOf, runDeps, type CmdDeps } from "../src/request-cmd";
import { allowOutput, rmTargetOfCommand, rmTargetOfTool, rmVerdict, type RmFacts } from "../src/rm-allow";
import { approve, deny } from "../src/request-run";
import { Decision, createRequest, effectiveStatus, listRequests, PERMISSION_KIND, readRequest, Status } from "../src/request-store";
import { safeRmAllow } from "../src/guard";
import { DECLINED_MESSAGE, POLL_MS, promptArgv, promptOutput, SELF_PROMPTING, TIMEOUT_MESSAGE, TOO_LONG_MESSAGE, tooLong, waitForAnswer } from "../src/permission-prompt";
import { describeRequest } from "../src/request-view";
import { emptyModel, reload, renderRequests, stepRequests, waitingCount } from "../src/requests-view";
import { scaffoldOrchestration } from "../src/scaffold";
import { ReviewStatus, type WorkspaceState } from "../src/state";

let base: string;
let clock: number;
let d: CmdDeps;
let ran: number;

beforeEach(() => {
  base = realpathSync(mkdtempSync(join(tmpdir(), "perm-")));
  const root = join(base, "w");
  mkdirSync(join(root, "ws1", "app"), { recursive: true });
  mkdirSync(join(base, "home"));
  clock = 1_000_000_000;
  ran = 0;
  d = {
    meta: join(root, ".overbridge"),
    root,
    home: join(base, "home"),
    env: { PATH: process.env.PATH },
    cwd: join(root, "ws1", "app"),
    ws: "ws1",
    real: realPath,
    now: () => clock,
    sleep: async (ms) => {
      clock += ms;
    },
    config: defaultRequestConfig(),
    underAgent: false,
    interactive: true,
    confirm: () => true,
    exec: async () => {
      ran++;

      return { exit: 0, timedOut: false, truncated: false, output: "", ms: 1 };
    },
  };
});

afterEach(() => rmSync(base, { recursive: true, force: true }));

const TIMEOUT = 300_000;

const prompt = (argv = ["Bash", "git push"], over: Partial<Parameters<typeof createRequest>[1]> = {}) => {
  const made = createRequest(d.meta, { argv, cwd: d.cwd, ws: "ws1", why: "", tainted: false, taint: [], timeoutMs: TIMEOUT, kind: PERMISSION_KIND, ...over }, { ...limitsOf(d.config), expiryMs: TIMEOUT }, clock);

  if (!made.ok) throw new Error(made.reason);

  return made.record;
};

describe("a permission prompt in the request store", () => {
  test("is stored with its kind, expires at the prompt timeout and reads back", () => {
    const rec = prompt();

    expect(rec.kind).toBe(PERMISSION_KIND);
    expect(rec.expiresAt - rec.createdAt).toBe(TIMEOUT);
    expect(readRequest(d.meta, rec.id)).toEqual(rec);
    expect(effectiveStatus(rec, clock + TIMEOUT)).toBe(Status.Expired);
  });

  test("a file whose kind was changed no longer verifies", () => {
    const rec = prompt();
    const file = join(d.meta, "requests", `${rec.id}.json`);
    const raw = JSON.parse(readFileSync(file, "utf8"));
    delete raw.kind;
    writeFileSync(file, JSON.stringify(raw));
    expect(readRequest(d.meta, rec.id)).toBeUndefined();
    writeFileSync(file, JSON.stringify({ ...raw, kind: "other" }));
    expect(readRequest(d.meta, rec.id)).toBeUndefined();
  });

  test("the per-workspace pending and hourly caps do not apply, and do not use up a command request's", () => {
    for (let i = 0; i < 25; i++) prompt(["Bash", `cmd ${i}`]);
    const made = createRequest(d.meta, { argv: ["git", "status"], cwd: d.cwd, ws: "ws1", why: "x", tainted: false, taint: [], timeoutMs: 1000 }, limitsOf(d.config), clock);

    expect(made.ok).toBe(true);
    expect(listRequests(d.meta)).toHaveLength(26);
  });
});

describe("deciding a prompt", () => {
  test("allowing it once runs nothing and marks it done for the waiting hook", async () => {
    const rec = prompt();
    const out = await approve(rec.id, Decision.Once, rec.digest, runDeps(d));

    expect(out.ok).toBe(true);
    expect(ran).toBe(0);
    expect(readRequest(d.meta, rec.id)).toMatchObject({ status: Status.Done, decision: Decision.Once });
  });

  test("it cannot be allowed for the workspace, and a changed digest or an expired prompt is refused", async () => {
    const rec = prompt();

    expect(await approve(rec.id, Decision.Workspace, rec.digest, runDeps(d))).toMatchObject({ ok: false });
    expect(await approve(rec.id, Decision.Once, "0".repeat(64), runDeps(d))).toMatchObject({ ok: false });
    clock += TIMEOUT;
    expect(await approve(rec.id, Decision.Once, rec.digest, runDeps(d))).toMatchObject({ ok: false });
    expect(ran).toBe(0);
  });

  test("declining it does not block the same tool call for an hour", () => {
    const rec = prompt();

    expect(deny(rec.id, rec.digest, runDeps(d)).ok).toBe(true);
    expect(readRequest(d.meta, rec.id)?.status).toBe(Status.Denied);
    expect(() => prompt()).not.toThrow();
  });
});

describe("the hook", () => {
  test("the argv is the tool and its input: a command as is, anything else as JSON, never an option-like or empty program", () => {
    expect(promptArgv({ tool_name: "Bash", tool_input: { command: "git push" } })).toEqual(["Bash", "git push"]);
    expect(promptArgv({ tool_name: "Edit", tool_input: { file_path: "/a" } })).toEqual(["Edit", '{"file_path":"/a"}']);
    expect(promptArgv({ tool_name: "--x" })[0]).toBe("x");
    expect(promptArgv({})[0]).toBe("unknown-tool");
    expect(promptArgv({ tool_name: "Bash", tool_input: { command: "a\0b" } })[1]).toBe("ab");
  });

  test("allow and deny are Claude's PermissionRequest decisions, and a deny tells the agent to carry on", () => {
    expect(JSON.parse(promptOutput("allowed"))).toEqual({ hookSpecificOutput: { hookEventName: "PermissionRequest", decision: { behavior: "allow" } } });
    expect(JSON.parse(promptOutput("declined")).hookSpecificOutput.decision).toEqual({ behavior: "deny", message: DECLINED_MESSAGE });
    expect(JSON.parse(promptOutput("timeout")).hookSpecificOutput.decision).toEqual({ behavior: "deny", message: TIMEOUT_MESSAGE });
    expect(TIMEOUT_MESSAGE).toContain("carry on with other work");
    expect(JSON.parse(promptOutput("too-long")).hookSpecificOutput.decision).toEqual({ behavior: "deny", message: TOO_LONG_MESSAGE });
  });

  test("a call too long to show in full is declined, never approved from a cut-off summary", () => {
    expect(tooLong({ tool_name: "Bash", tool_input: { command: "x".repeat(4096) } })).toBe(false);
    expect(tooLong({ tool_name: "Bash", tool_input: { command: "x".repeat(4097) } })).toBe(true);
    expect(tooLong({ tool_name: "Write", tool_input: { content: "y".repeat(5000) } })).toBe(true);
    expect(promptArgv({ tool_name: "Bash", tool_input: { command: "x".repeat(4096) } })[1]).toHaveLength(4096);
  });

  test("a question or plan approval is left to Claude's own prompt", () => {
    expect(SELF_PROMPTING).toEqual(["AskUserQuestion", "ExitPlanMode"]);
  });

  const wait = (rec: { id: string }, act?: (n: number) => void) => {
    let polls = 0;

    return waitForAnswer({
      read: () => readRequest(d.meta, rec.id),
      now: () => clock,
      sleep: async (ms) => {
        clock += ms;
        act?.(++polls);
      },
    });
  };

  test("waits while pending, then reads the user's answer", async () => {
    const rec = prompt();
    expect(await wait(rec, (n) => n === 3 && void approve(rec.id, Decision.Once, rec.digest, runDeps(d)))).toBe("allowed");
    const other = prompt(["Bash", "rm x"]);
    expect(await wait(other, (n) => n === 2 && void deny(other.id, other.digest, runDeps(d)))).toBe("declined");
  });

  test("nobody answering reaches the timeout in fake time, and a vanished prompt is declined", async () => {
    const rec = prompt();
    const start = clock;

    expect(await wait(rec)).toBe("timeout");
    expect(clock - start).toBeGreaterThanOrEqual(TIMEOUT);
    expect(clock - start).toBeLessThan(TIMEOUT + POLL_MS);
    rmSync(join(d.meta, "requests", `${rec.id}.json`));
    expect(await wait(rec)).toBe("gone");
  });
});

describe("the inbox", () => {
  const NOW = clockNow();

  function clockNow() {
    return 1_000_000_000;
  }

  test("shows a prompt as one, allows it only once and says what the answer does", () => {
    const rec = prompt();
    const model = reload(emptyModel(), [rec], NOW);

    expect(describeRequest(rec, NOW)[0]).toContain("permission prompt");
    expect(renderRequests(model, NOW, 24, 100).join("\n")).toContain("PERM");
    expect(stepRequests(model, "A").model.pending?.prompt).toContain("Allow this tool call once");
    expect(stepRequests(model, "d").model.pending?.prompt).toContain("Decline this permission prompt");
    expect(stepRequests(model, "w").model.notice).toContain("only be allowed once");
    expect(waitingCount([rec], NOW)).toEqual({ count: 1, tainted: 0 });
  });
});

describe("the PermissionRequest hook in the settings", () => {
  let root: string;
  const saved = process.env.OVERBRIDGE_ROOT;

  beforeAll(() => {
    root = realpathSync(mkdtempSync(join(tmpdir(), "perm-scaf-")));
    process.env.OVERBRIDGE_ROOT = root;
  });

  afterAll(() => {
    if (saved === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = saved;
    rmSync(root, { recursive: true, force: true });
  });

  const hooks = () => JSON.parse(readFileSync(scaffoldOrchestration("@root"), "utf8")).hooks.PermissionRequest;

  test("off by default: only the state hook; on: the gate too, with a timeout past the wait", () => {
    expect(hooks()).toHaveLength(1);
    expect(hooks()[0].hooks).toHaveLength(1);
    writeFileSync(rootConfigPath(), "request:\n  prompts: true\n  prompt-timeout-seconds: 120\n");
    expect(hooks()[0].hooks).toHaveLength(2);
    expect(hooks()[0].hooks[1]).toMatchObject({ type: "command", timeout: 150 });
    expect(hooks()[0].hooks[1].command).toMatch(/ permission-gate$/);
    writeFileSync(rootConfigPath(), "request:\n  prompts: true\n  enabled: false\n");
    expect(hooks()[0].hooks).toHaveLength(1);
  });
});

describe("rm of a workspace the orchestrator may run without a prompt", () => {
  test("only the plain command or the tool without force names a target", () => {
    expect(rmTargetOfCommand("overbridge rm gh-app-12")).toBe("gh-app-12");
    expect(rmTargetOfCommand("ws rm w1")).toBe("w1");

    for (const bad of ["overbridge rm w1 --force", "overbridge rm -f w1", "overbridge rm w1 w2", "overbridge rm", "overbridge rm ../x", "FOO=1 overbridge rm w1", "overbridge rm w1 && overbridge rm w2", "overbridge rm w1; echo", "overbridge rm $(echo w1)", "overbridge rm w1 > f", "overbridge icebox w1", "echo overbridge rm w1"]) {
      expect(rmTargetOfCommand(bad)).toBeUndefined();
    }

    expect(rmTargetOfTool("mcp__overbridge__rm", { workspace: "w1" })).toBe("w1");
    expect(rmTargetOfTool("mcp__overbridge__rm", { workspace: "w1", force: false })).toBe("w1");
    expect(rmTargetOfTool("mcp__overbridge__rm", { workspace: "w1", force: true })).toBeUndefined();
    expect(rmTargetOfTool("mcp__overbridge__rm", { workspace: "w1", extra: 1 })).toBeUndefined();
    expect(rmTargetOfTool("mcp__overbridge__rm", { workspace: "../x" })).toBeUndefined();
    expect(rmTargetOfTool("mcp__overbridge__icebox", { workspace: "w1" })).toBeUndefined();
  });

  const SHA = "a".repeat(40);
  const marked = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "t", repos: { app: { branch: "b" } }, cleanup: { reason: "done", at: "t", heads: { app: SHA } }, ...over });
  const facts = (over: Partial<RmFacts> = {}): RmFacts => ({ workspace: marked(), repos: { app: { sha: SHA, pr: false } }, unsaved: [], ...over });

  test("a live mark and nothing unsaved is allowed", () => {
    expect(rmVerdict("w1", facts())).toEqual({ ok: true });
    expect(JSON.parse(allowOutput("w1")).hookSpecificOutput).toMatchObject({ hookEventName: "PreToolUse", permissionDecision: "allow" });
  });

  test("the allow carries the guard's advice in the same single JSON object", () => {
    const out = allowOutput("w1", "use the rm tool");

    expect(JSON.parse(out).hookSpecificOutput).toMatchObject({ permissionDecision: "allow", additionalContext: "use the rm tool" });
    expect(out.includes("\n")).toBe(false);
  });

  describe("the guard's shortcut", () => {
    const orch = { OVERBRIDGE_TAB: "@root" };
    const rm = { tool_name: "Bash", tool_input: { command: "overbridge rm w1" } };

    test("a workspace agent never gets it, nor does a call that is not an rm", async () => {
      expect(await safeRmAllow(rm, {})).toBeUndefined();
      expect(await safeRmAllow(rm, { ...orch, OVERBRIDGE_NAME: "w2" })).toBeUndefined();
      expect(await safeRmAllow({ tool_name: "Bash", tool_input: { command: "ls" } }, orch)).toBeUndefined();
      expect(await safeRmAllow({ tool_name: "Bash", tool_input: { command: "overbridge rm w1 --force" } }, orch)).toBeUndefined();
    });

    test("an unmarked or unknown workspace, or facts that cannot be read, is no shortcut and never throws", async () => {
      expect(await safeRmAllow(rm, orch)).toBeUndefined();
    });
  });

  const refused: [string, Partial<RmFacts>, string][] = [
    ["an unknown workspace", { workspace: undefined }, "no workspace"],
    ["no mark", { workspace: marked({ cleanup: undefined }) }, "not marked ready"],
    ["a commit since the mark", { repos: { app: { sha: "b".repeat(40), pr: false } } }, "not marked ready"],
    ["a PR since the mark", { repos: { app: { sha: SHA, pr: true } } }, "not marked ready"],
    ["unsaved work", { unsaved: ["app"] }, "unsaved work in app"],
    ["proposals the user has not decided", { openProposals: 2 }, "2 proposals still wait on the user"],
    ["an admin workspace", { workspace: marked({ admin: { since: "t" } }) }, "admin"],
    ["a review environment", { workspace: marked({ review: { slug: "o/r", pr: 1, status: ReviewStatus.Ready, since: "t" } }) }, "review environment"],
    ["a workspace already being removed", { workspace: marked({ removing: { since: "t" } }) }, "already being removed"],
  ];

  test.each(refused)("%s is refused", (_name, over, why) => {
    const v = rmVerdict("w1", facts(over));

    expect(v.ok).toBe(false);
    expect(v.ok ? "" : v.reason).toContain(why);
  });
});
