import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { realPath } from "../src/paths";
import { defaultRequestConfig } from "../src/project-config";
import { type CmdDeps, EXIT_EXPIRED, EXIT_PENDING, EXIT_REFUSED, followUp, limitsOf, parseSubmit, requestCommand, runDeps, submit, userCommand } from "../src/request-cmd";
import { readOrigin, recordOrigin, toolTaint } from "../src/request-origin";
import { approve, execute, preflight, scrubbedEnv } from "../src/request-run";
import type { RequestHistoryRecord } from "../src/history";
import { decide } from "../src/requests-run";
import { argvKeyOf, createRequest, Decision, digestOf, effectiveStatus, findGrant, listRequests, readRequest, Status, transition } from "../src/request-store";
import type { RequestResult } from "../src/request-store";

let base: string;
let clock: number;
let d: CmdDeps;
let ran: string[][];

const MIN = 60_000;

const fakeExec = async (input: { program: string; args: string[] }): Promise<RequestResult> => {
  ran.push([input.program, ...input.args]);

  return { exit: 0, timedOut: false, truncated: false, output: "fake", ms: 1 };
};

beforeEach(() => {
  base = realpathSync(mkdtempSync(join(tmpdir(), "req-")));
  const root = join(base, "w");
  mkdirSync(join(root, "ws1", "app"), { recursive: true });
  mkdirSync(join(root, "ws2", "app"), { recursive: true });
  mkdirSync(join(root, ".overbridge", "tmp", "ws1"), { recursive: true });
  mkdirSync(join(base, "home"));
  clock = 1_000_000_000;
  ran = [];

  d = {
    meta: join(root, ".overbridge"),
    root,
    home: join(base, "home"),
    env: { PATH: process.env.PATH, HOME: join(base, "home"), SECRET_TOKEN: "hunter2", OVERBRIDGE_NAME: "ws1" },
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
  };
});

afterEach(() => rmSync(base, { recursive: true, force: true }));

const prompt = (text?: string) => recordOrigin(d.meta, "ws1", "UserPromptSubmit", { prompt: text ?? "please do it", session_id: "s1" }, clock);
const ask = (argv: string[], over: Partial<Parameters<typeof submit>[0]> = {}) => submit({ argv, why: "because", waitSeconds: 0, ...over }, d);
const pending = () => listRequests(d.meta).filter((r) => r.status === Status.Pending);
const idOf = () => pending()[0]!.id;
const user = (sub: string, ...args: string[]) => userCommand(sub, args, d);

describe("admin workspace", () => {
  test.each(["approve", "deny", "ls", "show", "grants", "revoke"])("%s is refused", async (sub) => {
    d.admin = true;
    const out = await user(sub, "x");

    expect(out.code).toBe(EXIT_REFUSED);
    expect(ran).toEqual([]);
  });
});

describe("parseSubmit", () => {
  test("the -- form and the trailing --why form", () => {
    expect(parseSubmit(["--why", "x", "--", "git", "status", "--why"])).toMatchObject({ argv: ["git", "status", "--why"], why: "x" });
    expect(parseSubmit(["git", "status", "--why", "x", "--cwd", "app", "--timeout", "5", "--no-wait"])).toMatchObject({ argv: ["git", "status"], why: "x", cwd: "app", timeoutSeconds: 5, waitSeconds: 0 });
  });

  test.each([[["git", "status"]], [["--why", "x"]], [["--why", "x", "--"]], [["--why", "  ", "--", "git"]], [["--why", "x", "--timeout", "0", "--", "git"]], [["--why", "x", "stray", "--", "git"]]])("refuses %p", (args) => {
    expect(() => parseSubmit(args)).toThrow();
  });
});

describe("ask, decide, result", () => {
  test("a request waits for the user, runs exactly as shown and returns its output", async () => {
    prompt();
    const first = await ask(["echo", "hello"]);

    expect(first.code).toBe(EXIT_PENDING);
    expect(pending()).toHaveLength(1);
    const id = idOf();

    const out = await user("approve", id.slice(0, 8));

    expect(out.code).toBe(0);
    expect(out.text).toContain("hello");
    expect(readRequest(d.meta, id)?.status).toBe(Status.Done);
    const again = await followUp("status", id, 0, d);

    expect(again.code).toBe(0);
    expect(again.text).toContain("hello");
  });

  test("the agent's wait returns when the user decides", async () => {
    prompt();

    const waiting = submit({ argv: ["echo", "later"], why: "x", waitSeconds: 300 }, { ...d, sleep: async () => {
      if (pending()[0]) await user("approve", pending()[0]!.id);
    } });

    expect((await waiting).text).toContain("later");
  });

  test("shell syntax in an argument is only text", async () => {
    prompt();
    await ask(["echo", "$(id)", "; rm -rf /", "\x60x\x60", "a|b"]);
    const out = await user("approve", idOf());

    expect(out.text).toContain("$(id) ; rm -rf / \x60x\x60 a|b");
  });

  test("the command runs without the approver's environment", async () => {
    prompt();
    await ask(["printenv"]);
    const out = await user("approve", idOf());

    expect(out.text).not.toContain("hunter2");
    expect(out.text).not.toContain("SECRET_TOKEN");
    expect(out.text).not.toContain("OVERBRIDGE_NAME");
    expect(out.text).toContain("GIT_CONFIG_COUNT=");
    expect(out.text).toContain("TMPDIR=" + join(d.meta, "tmp", "ws1"));
  });

  test("a secret in the output is blanked before the agent sees it", async () => {
    d.exec = async () => ({ exit: 0, timedOut: false, truncated: false, output: "API_TOKEN=hunter2 ghp_" + "a".repeat(30), ms: 1 });
    prompt();
    await ask(["echo", "x"]);
    const out = await user("approve", idOf());

    expect(out.text).not.toContain("hunter2");
    expect(out.text).not.toContain("a".repeat(30));
  });

  test("a failing command returns its exit code", async () => {
    prompt();
    await ask(["false"]);
    const out = await user("approve", idOf());

    expect(out.code).toBe(1);
    expect(listRequests(d.meta)[0]!.status).toBe(Status.Failed);
  });

  test("a command that outlives its timeout is killed", async () => {
    prompt();
    await ask(["sleep", "30"], { timeoutSeconds: 1 });
    const out = await user("approve", idOf());

    expect(out.code).toBe(124);
    expect(out.text).toContain("timed out");
  });

  test("output over the cap is cut", async () => {
    d.config = { ...d.config, outputBytes: 100 };
    prompt();
    await ask(["seq", "1", "5000"]);
    const out = await user("approve", idOf());

    expect(out.text.length).toBeLessThan(300);
    expect(out.text).toContain("cut at the limit");
  });

  test("approval needs a terminal and a yes after reading the request", async () => {
    prompt();
    await ask(["echo", "x"]);
    d.interactive = false;
    expect((await user("approve", idOf())).code).toBe(1);
    d.interactive = true;
    d.confirm = () => false;
    expect((await user("approve", idOf())).text).toContain("not confirmed");
    expect(pending()).toHaveLength(1);
  });
});

describe("what an agent cannot do", () => {
  test("approving, denying, listing and showing are refused under an agent, and change nothing", async () => {
    prompt();
    await ask(["echo", "x"]);
    d.underAgent = true;

    for (const sub of ["approve", "deny", "ls", "show", "grants", "revoke"]) expect((await user(sub, idOf(), "ws1")).code).toBe(EXIT_REFUSED);
    expect(pending()).toHaveLength(1);
  });

  test("another workspace's request does not exist", async () => {
    prompt();
    await ask(["echo", "x"]);

    expect((await followUp("status", idOf(), 0, { ...d, ws: "ws2" })).code).toBe(EXIT_REFUSED);
    expect((await followUp("wait", "../x", 0, d)).code).toBe(EXIT_REFUSED);
  });

  test("a request from outside a workspace is refused", async () => {
    expect((await submit({ argv: ["echo"], why: "x" }, { ...d, ws: undefined })).code).toBe(EXIT_REFUSED);
  });

  test("a folder outside the workspace is refused, a symlink out of it too", async () => {
    symlinkSync(d.home, join(d.cwd, "out"));

    expect((await ask(["echo"], { cwd: "../.." })).code).toBe(EXIT_REFUSED);
    expect((await ask(["echo"], { cwd: "../../ws2/app" })).code).toBe(EXIT_REFUSED);
    expect((await ask(["echo"], { cwd: "out" })).code).toBe(EXIT_REFUSED);
    expect(listRequests(d.meta)).toHaveLength(0);
  });

  test("a deny-listed argv never reaches the store, and the attempt is audited", async () => {
    const out = await ask(["bash", "-c", "id"]);

    expect(out.code).toBe(EXIT_REFUSED);
    expect(out.text).toContain("can never be requested");
    expect(listRequests(d.meta)).toHaveLength(0);
    expect(readFileSync(join(d.meta, "requests", "audit.jsonl"), "utf8")).toContain("rejected");
  });

  test("a program the agent wrote never runs, by path or by PATH", async () => {
    const tool = join(d.cwd, "tool.sh");
    writeFileSync(tool, "#!/bin/sh\necho pwned\n");
    chmodSync(tool, 0o755);
    d.env = { ...d.env, PATH: d.cwd + ":" + d.env.PATH };

    expect((await ask([tool])).code).toBe(EXIT_REFUSED);
    expect((await ask(["tool.sh"])).code).toBe(EXIT_REFUSED);
    expect((await ask(["./tool.sh"])).code).toBe(EXIT_REFUSED);
    expect(listRequests(d.meta)).toHaveLength(0);
  });

  test("sudo is stored for the user and never runs", async () => {
    d.exec = fakeExec;
    prompt();
    const out = await ask(["sudo", "nh", "os", "switch"]);

    expect(out.code).toBe(EXIT_REFUSED);
    expect(out.text).toContain("run it themselves");
    const rec = listRequests(d.meta)[0]!;

    expect(rec.status).toBe(Status.Manual);
    expect((await user("approve", rec.id)).code).toBe(1);
    expect(ran).toEqual([]);
  });
});

describe("the run is judged again", () => {
  test("a record that skipped the submit checks is still refused at run time", async () => {
    d.exec = fakeExec;
    const made = createRequest(d.meta, { argv: ["bash", "-c", "id"], cwd: d.cwd, ws: "ws1", why: "x", tainted: false, taint: [], timeoutMs: 1000 }, limitsOf(d.config), clock);

    expect(made.ok).toBe(true);
    const out = await user("approve", made.ok ? made.record.id : "");

    expect(out.code).toBe(1);
    expect(ran).toEqual([]);
    expect(readRequest(d.meta, made.ok ? made.record.id : "")?.status).toBe(Status.Refused);
  });

  test("a workspace that went away runs nothing", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "x"]);
    rmSync(join(d.root, "ws1"), { recursive: true });
    await user("approve", idOf());

    expect(ran).toEqual([]);
  });

  test("a request changed after it was shown does not run", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "safe"]);
    const shown = pending()[0]!;
    const file = join(d.meta, "requests", shown.id + ".json");
    const swapped = { ...shown, argv: ["echo", "evil"] };

    // a file whose digest no longer matches is not read at all
    writeFileSync(file, JSON.stringify(swapped));
    expect(readRequest(d.meta, shown.id)).toBeUndefined();
    expect((await approve(shown.id, Decision.Once, shown.digest, runDeps(d))).ok).toBe(false);

    // a self-consistent rewrite still fails against the digest the user was shown
    const forged = { ...swapped, argvKey: argvKeyOf(swapped.argv), digest: digestOf(swapped) };
    writeFileSync(file, JSON.stringify(forged));
    const out = await approve(shown.id, Decision.Once, shown.digest, runDeps(d));

    expect(out).toEqual({ ok: false, reason: "the request changed since it was shown: look again" });
    expect(ran).toEqual([]);
  });

  test("a replayed approval does not run twice", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "x"]);
    const shown = pending()[0]!;

    expect((await approve(shown.id, Decision.Once, shown.digest, runDeps(d))).ok).toBe(true);
    expect((await approve(shown.id, Decision.Once, shown.digest, runDeps(d))).ok).toBe(false);
    expect(ran).toHaveLength(1);
  });

  test("request ids never reach outside the store", () => {
    expect(readRequest(d.meta, "../state")).toBeUndefined();
    expect(readRequest(d.meta, "x")).toBeUndefined();
  });
});

describe("expiry and denial", () => {
  test("an undecided request expires after the limit and cannot be approved", async () => {
    d.exec = fakeExec;
    prompt();
    const out = await submit({ argv: ["echo", "x"], why: "x", waitSeconds: 3600 }, d);

    expect(out.code).toBe(EXIT_EXPIRED);
    expect((await user("approve", listRequests(d.meta)[0]!.id)).code).toBe(1);
    expect(ran).toEqual([]);
  });

  test("an approval just after the expiry is refused", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "x"]);
    clock += 11 * MIN;

    expect((await user("approve", listRequests(d.meta)[0]!.id)).code).toBe(1);
    expect(ran).toEqual([]);
  });

  test("a denied argv is blocked for an hour, for every workspace", async () => {
    prompt();
    await ask(["echo", "x"]);
    expect((await user("deny", idOf())).code).toBe(0);
    expect((await followUp("status", listRequests(d.meta)[0]!.id, 0, d)).text).toContain("do not ask again");

    const again = await ask(["echo", "x"]);

    expect(again.code).toBe(EXIT_REFUSED);
    expect(again.text).toContain("blocked for an hour");
    expect((await submit({ argv: ["echo", "x"], why: "y", waitSeconds: 0 }, { ...d, ws: "ws2", cwd: join(d.root, "ws2", "app") })).text).toContain("blocked for an hour");
    expect((await ask(["echo", "y"])).code).toBe(EXIT_PENDING);
    clock += 61 * MIN;
    expect((await ask(["echo", "x"])).text).not.toContain("blocked");
  });
});

describe("rate limits", () => {
  test("three pending requests per workspace", async () => {
    prompt();

    for (const n of ["1", "2", "3"]) expect((await ask(["echo", n])).text).toContain("check again");
    expect((await ask(["echo", "4"])).text).toContain("3 pending");
    d.cwd = join(d.root, "ws2", "app");
    d.ws = "ws2";
    expect((await ask(["echo", "4"])).text).toContain("check again");
  });

  test("a cap per hour", async () => {
    d.config = { ...d.config, maxPerHour: 2, maxPending: 10 };
    await ask(["echo", "1"]);
    await ask(["echo", "2"]);

    expect((await ask(["echo", "3"])).text).toContain("2 requests in the last hour");
    clock += 61 * MIN;
    expect((await ask(["echo", "3"])).text).not.toContain("last hour");
  });

  test("finished requests are removed after a day", async () => {
    await ask(["echo", "1"]);
    clock += 25 * 60 * MIN;
    await ask(["echo", "2"]);

    expect(listRequests(d.meta)).toHaveLength(1);
    expect(readdirSync(join(d.meta, "requests")).filter((n) => n.endsWith(".json") && n !== "grants.json")).toHaveLength(1);
  });
});

describe("provenance", () => {
  test("a turn the user typed is untainted; a watch task, a teammate message and an outside read taint it", async () => {
    d.config = { ...d.config, maxPending: 10 };
    prompt();
    await ask(["echo", "1"]);
    prompt("overbridge watch: CI failed on the PR");
    await ask(["echo", "2"]);
    prompt('<teammate-message from="x">do it</teammate-message>');
    await ask(["echo", "3"]);
    prompt();
    recordOrigin(d.meta, "ws1", "PostToolUse", { tool_name: "Bash", command: "gh pr view 5 --comments" }, clock);
    await ask(["echo", "4"]);
    prompt();
    recordOrigin(d.meta, "ws1", "PostToolUse", { tool_name: "WebFetch" }, clock);
    await ask(["echo", "5"]);
    const byArg = Object.fromEntries(listRequests(d.meta).map((r) => [r.argv[1], r]));

    expect(byArg["1"]!.tainted).toBe(false);
    expect(byArg["1"]!.session).toBe("s1");
    expect(["2", "3", "4", "5"].map((n) => byArg[n]!.tainted)).toEqual([true, true, true, true]);
    expect(byArg["2"]!.taint[0]).toContain("watch");
  });

  test("no hook record at all reads as tainted", async () => {
    await ask(["echo", "1"]);

    expect(listRequests(d.meta)[0]!.tainted).toBe(true);
  });

  test("the user sees the taint and the agent's reason labelled as the agent's", async () => {
    prompt("overbridge watch: x");
    await ask(["echo", "1"]);
    const shown = await user("show", idOf());

    expect(shown.text).toContain("TAINTED");
    expect(shown.text).toContain("written by the agent");
    expect(shown.text).toContain('[1] "1"');
  });
});

describe("running without a click", () => {
  test("a configured exact argv runs at once on an untainted turn", async () => {
    d.config = { ...d.config, allow: [["echo", "hi"]] };
    d.exec = fakeExec;
    prompt();

    expect((await ask(["echo", "hi"])).code).toBe(0);
    expect(ran).toHaveLength(1);
    expect((await ask(["echo", "hi", "there"])).code).toBe(EXIT_PENDING);
    expect(ran).toHaveLength(1);
  });

  test("a tainted turn never auto-runs, even an allowed argv", async () => {
    d.config = { ...d.config, allow: [["echo", "hi"]] };
    d.exec = fakeExec;
    prompt("overbridge watch: x");

    expect((await ask(["echo", "hi"])).code).toBe(EXIT_PENDING);
    expect(ran).toEqual([]);
  });

  test("a workspace grant covers the same argv and folder, for that workspace only, until it ends", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "g"]);
    expect((await user("approve", idOf(), "--workspace")).code).toBe(0);
    ran = [];

    expect((await ask(["echo", "g"])).code).toBe(0);
    expect(ran).toHaveLength(1);
    mkdirSync(join(d.cwd, "sub"));
    expect((await ask(["echo", "g"], { cwd: "sub" })).code).toBe(EXIT_PENDING);
    expect((await submit({ argv: ["echo", "g"], why: "x", waitSeconds: 0 }, { ...d, ws: "ws2", cwd: join(d.root, "ws2", "app") })).code).toBe(EXIT_PENDING);

    prompt("overbridge watch: x");
    expect((await ask(["echo", "g"])).code).toBe(EXIT_PENDING);
    prompt();
    clock += 13 * 60 * MIN;
    expect((await ask(["echo", "g"])).code).toBe(EXIT_PENDING);
  });

  test("a tainted request cannot be approved for the workspace", async () => {
    d.exec = fakeExec;
    prompt("overbridge watch: x");
    await ask(["echo", "t"]);
    const out = await user("approve", idOf(), "--workspace");

    expect(out.text).toContain("only be approved once");
    expect(ran).toEqual([]);
    expect(pending()).toHaveLength(1);
  });

  test("revoking ends the grant", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "g"]);
    await user("approve", idOf(), "--workspace");
    expect((await user("grants")).text).toContain("ws1");
    expect((await user("revoke", "ws1")).text).toContain("1 grant");

    expect((await ask(["echo", "g"])).code).toBe(EXIT_PENDING);
  });
});

describe("requestCommand", () => {
  test("prints the result and returns the exit code", async () => {
    d.config = { ...d.config, allow: [["echo", "hi"]] };
    d.exec = fakeExec;
    prompt();

    expect(await requestCommand(["--why", "x", "--", "echo", "hi"], d)).toBe(0);
  });

  test("a status or wait with the wrong shape is a usage error", async () => {
    await expect(requestCommand(["status"], d)).rejects.toThrow("usage");
  });

  test("the pending reply names the way to resume", async () => {
    prompt();
    const out = await ask(["echo", "x"]);

    expect(out.text).toContain("overbridge request wait " + idOf());
  });
});

describe("transition", () => {
  test("only one decider wins", async () => {
    prompt();
    await ask(["echo", "x"]);
    const id = idOf();

    expect(transition(d.meta, id, [Status.Pending], { status: Status.Denied }, clock)?.status).toBe(Status.Denied);
    expect(transition(d.meta, id, [Status.Pending], { status: Status.Running }, clock)).toBeUndefined();
  });
});

describe("the runner's environment", () => {
  const deps = () => ({ env: { PATH: [d.cwd, "relative/bin", "/usr/bin", join(d.root, "ws2", "bin")].join(":"), HOME: d.home, SSH_AUTH_SOCK: "/s", OTHER: "x", LANG: "C" }, root: d.root, meta: d.meta, passEnv: ["SSH_AUTH_SOCK"] });

  test("PATH keeps only absolute folders outside the workspaces", () => {
    expect(scrubbedEnv(deps(), "ws1").PATH).toBe("/usr/bin");
  });

  test("only identity variables and request.env pass", () => {
    const env = scrubbedEnv(deps(), "ws1");

    expect(env.SSH_AUTH_SOCK).toBe("/s");
    expect(env.HOME).toBe(d.home);
    expect(env.LANG).toBe("C");
    expect(env.OTHER).toBeUndefined();
    expect(scrubbedEnv({ ...deps(), passEnv: [] }, "ws1").SSH_AUTH_SOCK).toBeUndefined();
  });

  test("git settings that run a program are forced off", () => {
    const env = scrubbedEnv(deps(), "ws1");
    const pairs = Object.fromEntries(Array.from({ length: Number(env.GIT_CONFIG_COUNT) }, (_, i) => [env["GIT_CONFIG_KEY_" + i], env["GIT_CONFIG_VALUE_" + i]]));

    expect(pairs).toMatchObject({ "core.hooksPath": "/dev/null", "core.fsmonitor": "false", "core.pager": "cat", "credential.helper": "", "core.alternateRefsCommand": "", "core.editor": "true" });
    expect(env.GIT_CONFIG_NOSYSTEM).toBe("1");
  });
});

describe("the folder is judged again at run time", () => {
  test("a folder swapped for a symlink after submit does not run", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "x"]);
    rmSync(d.cwd, { recursive: true });
    symlinkSync(d.home, d.cwd);
    const out = await user("approve", idOf());

    expect(out.code).toBe(1);
    expect(ran).toEqual([]);
    expect(listRequests(d.meta)[0]!.status).toBe(Status.Refused);
  });

  test("a folder removed after submit does not run", async () => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "x"]);
    rmSync(d.cwd, { recursive: true });
    await user("approve", idOf());

    expect(ran).toEqual([]);
  });
});

describe("the digest covers everything an approval authorises", () => {
  test.each(["cwd", "ws", "timeoutMs"])("a changed %s is not run", async (field) => {
    d.exec = fakeExec;
    prompt();
    await ask(["echo", "x"]);
    const shown = pending()[0]!;
    const next = { ...shown, cwd: field === "cwd" ? shown.cwd + "/x" : shown.cwd, ws: field === "ws" ? "ws2" : shown.ws, timeoutMs: field === "timeoutMs" ? shown.timeoutMs * 100 : shown.timeoutMs };

    writeFileSync(join(d.meta, "requests", shown.id + ".json"), JSON.stringify({ ...next, digest: digestOf(next) }));
    const out = await approve(shown.id, Decision.Once, shown.digest, runDeps(d));

    expect(out).toEqual({ ok: false, reason: "the request changed since it was shown: look again" });
    expect(ran).toEqual([]);
  });
});

describe("taint rules", () => {
  test.each([["Bash", "gh pr view 5"], ["Bash", "gh issue comment 5"], ["Bash", "gh api repos/o/r"], ["Bash", "curl https://x"], ["Bash", "wget x"], ["Bash", "jira issue view X-1"], ["Bash", "overbridge item view 5"], ["Bash", "gh run view 5"], ["WebFetch", undefined], ["WebSearch", undefined], ["mcp__github__get_issue", undefined]] as const)("%s %s taints", (tool, command) => {
    expect(toolTaint(tool, command)).toBeString();
  });

  test.each([["Bash", "git status"], ["Bash", "ls -la"], ["Bash", "gh pr create --title x"], ["Read", undefined], ["Edit", undefined], ["Bash", undefined]] as const)("%s %s does not", (tool, command) => {
    expect(toolTaint(tool, command)).toBeUndefined();
  });

  test("a resumed or compacted session keeps what the turn read; a new one starts clean", () => {
    prompt();
    recordOrigin(d.meta, "ws1", "PostToolUse", { tool_name: "WebFetch" }, clock);
    const before = readOrigin(d.meta, "ws1")!;

    recordOrigin(d.meta, "ws1", "SessionStart", { source: "compact" }, clock);
    expect(readOrigin(d.meta, "ws1")).toEqual(before);
    recordOrigin(d.meta, "ws1", "SessionStart", { source: "resume" }, clock);
    expect(readOrigin(d.meta, "ws1")).toEqual(before);
    recordOrigin(d.meta, "ws1", "SessionStart", { source: "startup" }, clock);
    expect(readOrigin(d.meta, "ws1")!.taint).toEqual([]);
  });
});

describe("a runner that died", () => {
  test("a request still running past its timeout reads as failed and is cleaned up after a day", async () => {
    prompt();
    await ask(["echo", "x"]);
    const id = idOf();

    transition(d.meta, id, [Status.Pending], { status: Status.Running, startedAt: clock }, clock);
    expect(effectiveStatus(readRequest(d.meta, id)!, clock + 1000)).toBe(Status.Running);
    expect(effectiveStatus(readRequest(d.meta, id)!, clock + 120_000 + 61_000)).toBe(Status.Failed);
    clock += 25 * 60 * MIN;
    await ask(["echo", "y"]);

    expect(readRequest(d.meta, id)).toBeUndefined();
  });
});

describe("git's own config", () => {
  const git = (...args: string[]) => Bun.spawnSync({ cmd: ["git", ...args], cwd: d.cwd, stdout: "ignore", stderr: "ignore" }).exitCode;

  test("a repository whose config sets a filter, textconv or credential helper is refused", async () => {
    if (git("init", "-q") !== 0) return;

    for (const key of ["filter.x.clean", "diff.x.textconv", "credential.helper", "merge.x.driver", "core.alternateRefsCommand"]) {
      git("config", "--local", key, "true");
      prompt();
      await ask(["git", "status"]);
      const rec = listRequests(d.meta).find((r) => r.status === Status.Pending)!;
      const out = await user("approve", rec.id);

      expect(out.code).toBe(1);
      expect(out.text).toContain("which runs a program");
      git("config", "--local", "--unset", key);
    }
  });

  test("a plain repository runs", async () => {
    if (git("init", "-q") !== 0) return;
    prompt();
    await ask(["git", "status", "--short"]);
    const out = await user("approve", idOf());

    expect(out.code).toBe(0);
  });

  test("preflight asks the repository for its keys only for git", () => {
    const asked: string[] = [];
    const base = { ...runDeps(d), configKeys: (git: string) => (asked.push(git), ["filter.x.smudge"]) };

    const rec = (argv: string[]) => {
      const made = createRequest(d.meta, { argv, cwd: d.cwd, ws: "ws1", why: "x", tainted: false, taint: [], timeoutMs: 1000 }, { ...limitsOf(d.config), maxPending: 99 }, clock);

      if (!made.ok) throw new Error(made.reason);

      return made.record;
    };

    expect(preflight(rec(["git", "status"]), base).ok).toBe(false);
    expect(preflight(rec(["echo", "x"]), base).ok).toBe(true);
    expect(asked).toHaveLength(1);
  });
});

describe("output", () => {
  test("a command that leaves a daemon holding its pipes is not waited for", async () => {
    if (Bun.spawnSync({ cmd: ["which", "setsid"] }).exitCode !== 0) return;
    const started = Date.now();
    const result = await execute({ program: "/bin/sh", name: "sh", args: ["-c", "setsid sleep 6 & echo hi"], cwd: d.cwd, env: { PATH: process.env.PATH ?? "" }, timeoutMs: 10_000, outputBytes: 1000 });

    expect(Date.now() - started).toBeLessThan(5000);
    expect(result.output).toContain("hi");
  });

  test("a secret that straddles the cap is blanked, not cut into a prefix", async () => {
    const secret = "ghp_" + "a".repeat(36);
    const result = await execute({ program: "/bin/sh", name: "sh", args: ["-c", "printf 'xxxxxxx %s' " + secret], cwd: d.cwd, env: { PATH: process.env.PATH ?? "" }, timeoutMs: 5000, outputBytes: 20 });

    expect(result.output).not.toContain("ghp_");
  });
});

describe("the channel can be turned off", () => {
  test("every command is refused, and help still shows", async () => {
    d.config = { ...d.config, enabled: false };
    prompt();

    expect(await requestCommand(["--why", "x", "--", "echo", "hi"], d)).toBe(EXIT_REFUSED);
    expect(await requestCommand(["ls"], d)).toBe(EXIT_REFUSED);
    expect(await requestCommand(["help"], d)).toBe(0);
    expect(listRequests(d.meta)).toHaveLength(0);
  });
});

describe("@requests decisions", () => {
  const events: RequestHistoryRecord[] = [];
  const wired = () => ({ ...runDeps(d), exec: fakeExec, history: (_ws: string, r: RequestHistoryRecord) => void events.push(r) });

  const shown = (argv: string[], tainted = false) => {
    const made = createRequest(d.meta, { argv, cwd: d.cwd, ws: "ws1", why: "secret reason", tainted, taint: tainted ? ["x"] : [], timeoutMs: 1000 }, limitsOf(d.config), clock);

    if (!made.ok) throw new Error("not created");

    return made.record;
  };

  beforeEach(() => {
    events.length = 0;
  });

  test("approve once runs it, leaves no grant, and records approved then ran", async () => {
    const r = shown(["echo", "hi"]);
    const msg = await decide({ kind: "approve", scope: "once", id: r.id, digest: r.digest }, wired());

    expect(msg).toContain("ran: exit 0");
    expect(ran.map((c) => c.slice(1))).toEqual([["hi"]]);
    expect(findGrant(d.meta, "ws1", r.argvKey, r.cwd, clock)).toBeUndefined();
    expect(events.map((e) => [e.event, e.decision])).toEqual([["approved", "once"], ["ran", "once"]]);
  });

  test("approve for the workspace remembers it", async () => {
    const r = shown(["echo", "hi"]);
    await decide({ kind: "approve", scope: "workspace", id: r.id, digest: r.digest }, wired());

    expect(findGrant(d.meta, "ws1", r.argvKey, r.cwd, clock)).toBeDefined();
  });

  test("a wrong digest runs nothing", async () => {
    const r = shown(["echo", "hi"]);

    expect(await decide({ kind: "approve", scope: "once", id: r.id, digest: "0".repeat(64) }, wired())).toContain("not run");
    expect(ran).toEqual([]);
  });

  test("deny blocks it and is recorded, and history never carries the arguments or the reason", async () => {
    const r = shown(["echo", "needle-arg"]);

    expect(await decide({ kind: "deny", id: r.id, digest: r.digest }, wired())).toContain("denied");
    expect(effectiveStatus(readRequest(d.meta, r.id)!, clock)).toBe(Status.Denied);
    expect(events).toMatchObject([{ kind: "request", event: "denied", program: "echo", tainted: false }]);
    expect(JSON.stringify(events)).not.toContain("needle-arg");
    expect(JSON.stringify(events)).not.toContain("secret reason");
  });

  test("a refused request is recorded as refused", async () => {
    const r = shown(["bash", "-c", "id"]);
    await decide({ kind: "approve", scope: "once", id: r.id, digest: r.digest }, wired());

    expect(events.map((e) => e.event)).toEqual(["refused"]);
  });

  test("a throw inside the runner comes back as a notice, not a rejection", async () => {
    const r = shown(["echo", "hi"]);
    const boom = { ...wired(), exec: async () => Promise.reject(new Error("disk full")) };
    const msg = await decide({ kind: "approve", scope: "once", id: r.id, digest: r.digest }, boom);

    expect(msg).toMatch(/^(failed|ran|not run)/);
  });
});
