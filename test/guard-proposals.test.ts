import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { adminName, ADMIN_ASK, adminPrompt, isAdmin } from "../src/admin";
import { startAdmin } from "../src/admin-cmd";
import { adminOf, guardCommand, type GuardDeps, proposerOf, realPatchDeps } from "../src/proposal-cmd";
import { createProposal, isGuardSubcommand, listProposals, OPEN_LIMIT, patchProblem, plainText, ProposalStatus, readProposal, writeProposal } from "../src/proposal";
import { createReaper } from "../src/auto-remove";
import { targets } from "../src/cleanup-gather";
import { watchedClaims } from "../src/watch";
import type { State, WorkspaceState } from "../src/state";

let base: string;
let meta: string;
let config: string;
let asked: string[];
let answer: boolean;
const clock = 1_000_000;

const PATCH = "--- a/config.yml\n+++ b/config.yml\n@@ -1 +1,3 @@\n version: 1\n+request:\n+  max-pending: 5\n";

const deps = (over: Partial<GuardDeps> = {}): GuardDeps => ({
  meta,
  configFile: config,
  now: () => clock,
  ws: "ws1",
  admin: false,
  underAgent: false,
  interactive: true,
  confirm: (q) => {
    asked.push(q);

    return answer;
  },
  readFile: (p) => readFileSync(p, "utf8"),
  patch: realPatchDeps(),
  ...over,
});

beforeEach(() => {
  base = realpathSync(mkdtempSync(join(tmpdir(), "guard-")));
  meta = join(base, ".overbridge");
  mkdirSync(meta, { recursive: true });
  config = join(base, "config.yml");
  writeFileSync(config, "version: 1\n");
  asked = [];
  answer = true;
});

afterEach(() => rmSync(base, { recursive: true, force: true }));

const patchFile = (text: string) => {
  const f = join(base, "change.patch");
  writeFileSync(f, text);

  return f;
};

const idOf = () => listProposals(meta)[0]!.id;

describe("patchProblem", () => {
  test("a plain change to config.yml is fine", () => {
    expect(patchProblem(PATCH)).toBeUndefined();
  });

  test.each([
    ["empty", ""],
    ["another file", "--- a/other.yml\n+++ b/other.yml\n@@ -1 +1 @@\n-a\n+b\n"],
    ["a path outside", "--- a/../../etc/passwd\n+++ b/../../etc/passwd\n@@ -1 +1 @@\n-a\n+b\n"],
    ["a rename", "diff --git a/config.yml b/x\nrename from config.yml\nrename to x\n--- a/config.yml\n+++ b/config.yml\n"],
    ["a mode change", "diff --git a/config.yml b/config.yml\nold mode 100644\nnew mode 100755\n--- a/config.yml\n+++ b/config.yml\n"],
    ["a new file", "diff --git a/config.yml b/config.yml\nnew file mode 100644\n--- a/config.yml\n+++ b/config.yml\n"],
    ["no headers", "@@ -1 +1 @@\n-a\n+b\n"],
  ])("refuses %s", (_, patch) => {
    expect(patchProblem(patch)).toBeDefined();
  });

  test("a huge patch is refused", () => {
    expect(patchProblem(PATCH + "+" + "x".repeat(70_000))).toContain("KiB");
  });
});

describe("plainText", () => {
  test("escapes control and direction characters and keeps newlines", () => {
    const out = plainText("a\nb\x1b[2J\u{202e}c");

    expect(out).toContain("\n");
    expect(out).not.toContain("\x1b");
    expect(out).not.toContain("\u{202e}");
    expect(out).toContain("\\" + "u001b");
  });
});

describe("proposals", () => {
  test("any workspace proposes, with a reason", async () => {
    expect((await guardCommand(["propose", "--why", ""], deps())).code).toBe(1);
    const out = await guardCommand(["propose", "--why", "allow nh os test for the nix-home workspace"], deps());

    expect(out.code).toBe(0);
    expect(listProposals(meta)).toMatchObject([{ ws: "ws1", status: ProposalStatus.Proposed }]);
  });

  test("it needs a workspace", async () => {
    expect((await guardCommand(["propose", "--why", "x"], deps({ ws: undefined }))).code).toBe(1);
  });

  test("the open count is capped", () => {
    for (let i = 0; i < OPEN_LIMIT; i++) expect(createProposal(meta, { ws: "w", why: "x" }, clock).ok).toBe(true);
    expect(createProposal(meta, { ws: "w", why: "x" }, clock).ok).toBe(false);
  });

  test("a patch is drafted only when it applies and the result is a valid root config", async () => {
    await guardCommand(["propose", "--why", "raise the pending cap"], deps());
    const id = idOf();

    expect((await guardCommand(["draft", id, "--patch", patchFile(PATCH)], deps({ ws: "admin-home", admin: true }))).code).toBe(0);
    expect(readProposal(meta, id)).toMatchObject({ status: ProposalStatus.Drafted, draftedBy: "admin-home" });

    const bad = "--- a/config.yml\n+++ b/config.yml\n@@ -1 +1,2 @@\n version: 1\n+request: nonsense\n";
    expect((await guardCommand(["draft", id, "--patch", patchFile(bad)], deps())).text).toContain("not a valid root config");

    const stale = "--- a/config.yml\n+++ b/config.yml\n@@ -1 +1 @@\n-version: 9\n+version: 1\n";
    expect((await guardCommand(["draft", id, "--patch", patchFile(stale)], deps())).text).toContain("does not apply");
  });

  test("propose with a patch saves both, a bad patch still saves the proposal", async () => {
    expect((await guardCommand(["propose", "--why", "x", "--patch", patchFile(PATCH)], deps())).code).toBe(0);
    expect(listProposals(meta)[0]!.status).toBe(ProposalStatus.Drafted);
    expect((await guardCommand(["propose", "--why", "y", "--patch", patchFile("junk")], deps())).code).toBe(1);
    expect(listProposals(meta)).toHaveLength(2);
  });

  test("propose takes the diff inline, with line counts git can recount", async () => {
    const miscounted = "--- a/config.yml\n+++ b/config.yml\n@@ -1 +1,9 @@\n version: 1\n+request:\n+  max-pending: 5\n";

    expect((await guardCommand(["propose", "--why", "x", "--diff", miscounted], deps())).code).toBe(0);
    expect(listProposals(meta)[0]!.status).toBe(ProposalStatus.Drafted);
    expect(listProposals(meta)[0]!.patch).toBe(miscounted);
  });

  test("propose refuses a patch given twice, before saving anything", async () => {
    const out = await guardCommand(["propose", "--why", "x", "--diff", PATCH, "--patch", patchFile(PATCH)], deps());

    expect(out.code).toBe(1);
    expect(out.text).toContain("not both");
    expect(listProposals(meta)).toHaveLength(0);
  });

  test("a bad inline diff keeps the reason and says how to attach a fixed one", async () => {
    const out = await guardCommand(["propose", "--why", "y", "--diff", "junk"], deps());

    expect(out.code).toBe(1);
    expect(out.text).toContain("guard draft");
    expect(listProposals(meta)).toHaveLength(1);
  });

  test("an agent drafts a fixed diff onto its own proposal, never another workspace's", async () => {
    await guardCommand(["propose", "--why", "raise the cap", "--diff", "junk"], deps());
    const id = idOf().slice(0, 8);

    expect((await guardCommand(["draft", id, "--diff", PATCH], deps({ ws: "ws2", underAgent: true }))).code).toBe(77);
    expect((await guardCommand(["draft", id, "--diff", PATCH], deps({ underAgent: true }))).code).toBe(0);
    expect(readProposal(meta, idOf())!.patch).toBe(PATCH);
  });

  test("draft refuses a patch given twice and saves nothing", async () => {
    await guardCommand(["propose", "--why", "raise the cap"], deps());
    const out = await guardCommand(["draft", idOf().slice(0, 8), "--diff", PATCH, "--patch", patchFile(PATCH)], deps({ admin: true, underAgent: true }));

    expect(out.code).toBe(1);
    expect(out.text).toContain("not both");
    expect(readProposal(meta, idOf())!.patch).toBeUndefined();
  });

  test("an admin workspace drafts from an inline diff", async () => {
    await guardCommand(["propose", "--why", "raise the cap"], deps());
    const out = await guardCommand(["draft", idOf().slice(0, 8), "--diff", PATCH], deps({ admin: true, underAgent: true }));

    expect(out.code).toBe(0);
    expect(readProposal(meta, idOf())!.patch).toBe(PATCH);
  });

  test("show escapes the agent's words and draws the diff", async () => {
    await guardCommand(["propose", "--why", "real\n\x1b[2Jfake line", "--patch", patchFile(PATCH)], deps());
    const out = await guardCommand(["show", idOf().slice(0, 8)], deps());

    expect(out.text).toContain("written by the agent");
    expect(out.text).toContain("+  max-pending: 5");
    expect(out.text).not.toContain("\x1b");
  });
});

const drafted = async () => {
  await guardCommand(["propose", "--why", "raise the cap", "--patch", patchFile(PATCH)], deps());

  return idOf();
};

describe("apply", () => {
  test("shows the diff, asks, then writes the patched config with a backup", async () => {
    const id = await drafted();
    const out = await guardCommand(["apply", id], deps());

    expect(out.code).toBe(0);
    expect(asked[0]).toContain("+  max-pending: 5");
    expect(asked[0]).toContain("[y/N]");
    expect(readFileSync(config, "utf8")).toBe("version: 1\nrequest:\n  max-pending: 5\n");
    expect(readFileSync(join(meta, "proposals", id + ".before.yml"), "utf8")).toBe("version: 1\n");
    expect(readProposal(meta, id)!.status).toBe(ProposalStatus.Applied);
  });

  test("a no changes nothing", async () => {
    const id = await drafted();
    answer = false;

    expect((await guardCommand(["apply", id], deps())).code).toBe(1);
    expect(readFileSync(config, "utf8")).toBe("version: 1\n");
    expect(readProposal(meta, id)!.status).toBe(ProposalStatus.Drafted);
  });

  test("an agent, an admin workspace and a pipe cannot apply or reject", async () => {
    const id = await drafted();

    for (const over of [{ underAgent: true }, { admin: true }, { interactive: false }]) {
      for (const sub of ["apply", "reject"]) expect((await guardCommand([sub, id], deps(over))).code).not.toBe(0);
    }

    expect(readFileSync(config, "utf8")).toBe("version: 1\n");
    expect(asked).toEqual([]);
  });

});

describe("apply refusals", () => {
  test("a patch that no longer applies is refused at apply time", async () => {
    const id = await drafted();
    writeFileSync(config, "version: 1\nrequest:\n  max-pending: 2\n");
    const out = await guardCommand(["apply", id], deps());

    expect(out.code).toBe(1);
    expect(out.text).toContain("does not apply");
  });

  test("a config that changes while the user reads the diff is not overwritten", async () => {
    const id = await drafted();

    const out = await guardCommand(
      ["apply", id],
      deps({
        confirm: () => {
          writeFileSync(config, "version: 1\n# edited\n");

          return true;
        },
      }),
    );

    expect(out.text).toContain("changed while you were reading");
    expect(readFileSync(config, "utf8")).toBe("version: 1\n# edited\n");
  });

  test("a tampered patch in the store is judged again, not trusted", async () => {
    const id = await drafted();
    const p = readProposal(meta, id)!;
    writeProposal(meta, { ...p, patch: "--- a/other\n+++ b/other\n@@ -1 +1 @@\n-a\n+b\n" });

    expect((await guardCommand(["apply", id], deps())).text).toContain("may only change config.yml");
  });

  test("a symlinked config.yml is written through, not replaced", async () => {
    const id = await drafted();
    const real = join(base, "real.yml");
    writeFileSync(real, "version: 1\n");
    rmSync(config);
    symlinkSync(real, config);

    expect((await guardCommand(["apply", id], deps())).code).toBe(0);
    expect(lstatSync(config).isSymbolicLink()).toBe(true);
    expect(readFileSync(real, "utf8")).toContain("max-pending: 5");
  });

  test("reject marks it and keeps the config", async () => {
    const id = await drafted();

    expect((await guardCommand(["reject", id], deps())).code).toBe(0);
    expect(readProposal(meta, id)!.status).toBe(ProposalStatus.Rejected);
    expect((await guardCommand(["apply", id], deps())).text).toContain("already rejected");
  });

  test("an unknown or malformed id is refused", async () => {
    await drafted();

    expect((await guardCommand(["apply", "ffff"], deps())).code).toBe(1);
    expect((await guardCommand(["apply", "../x"], deps())).code).toBe(1);
  });
});

describe("subcommands", () => {
  test("the guard hook still owns every other word", () => {
    expect(isGuardSubcommand("apply")).toBe(true);
    expect(isGuardSubcommand("--agy")).toBe(false);
    expect(isGuardSubcommand(undefined)).toBe(false);
  });
});

describe("admin workspace", () => {
  const harness = (underAgent = false) => {
    const calls: string[] = [];

    return {
      calls,
      d: {
        underAgent,
        create: (n: string, r: string[]) => void calls.push("create " + n + " " + r.join(",")),
        mark: (n: string) => void calls.push("mark " + n),
        open: (n: string) => void calls.push("open " + n),
        now: () => new Date(0),
      },
    };
  };

  test("is named admin-<name>, marked before its tab opens", () => {
    const h = harness();

    expect(startAdmin(["start", "home", "-r", "nix-home"], h.d)).toBe("admin-home");
    expect(h.calls).toEqual(["create admin-home nix-home", "mark admin-home", "open admin-home"]);
    expect(adminName("admin-x")).toBe("admin-x");
    expect(startAdmin(["start"], harness().d)).toBe("admin-home");
  });

  test("an agent cannot start one", () => {
    const h = harness(true);

    expect(() => startAdmin(["start", "x"], h.d)).toThrow("outside Claude");
    expect(h.calls).toEqual([]);
  });

  test("usage errors start nothing", () => {
    const h = harness();

    for (const args of [[], ["stop"], ["start", "a", "b"], ["start", "-r"], ["start", "--x"]]) expect(() => startAdmin(args, h.d)).toThrow();
    expect(h.calls).toEqual([]);
  });

  test("the brief and the ask rules say what is stricter", () => {
    expect(adminPrompt()).toContain("secrets");
    expect(adminPrompt()).toContain("cannot approve");
    expect(ADMIN_ASK).toContain("Bash(git push:*)");
    expect(ADMIN_ASK).toContain("Write");
  });

  const ws = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "x", repos: { app: { branch: "b", pr: 3 } }, ...over });

  test("it is not watched, reaped or listed for cleanup", () => {
    expect(isAdmin(ws({ admin: { since: "x" } }))).toBe(true);
    expect(watchedClaims(ws())).not.toEqual([]);
    expect(watchedClaims(ws({ admin: { since: "x" } }))).toEqual([]);

    const state: State = { version: 1, workspaces: { a: ws({ admin: { since: "x" } }), b: ws() } };
    expect(targets(state).map((t) => t.ws)).toEqual(["b"]);

    const removed: string[] = [];
    const reap = createReaper({ now: () => 0, endedForGood: () => true, gitClean: () => true, remove: (t) => void removed.push(t), openProposals: () => 0 });
    reap([{ tab: "adm", admin: true }, { tab: "plain" }]);

    expect(removed).toEqual(["plain"]);
  });
});

describe("proposerOf", () => {
  const none = () => undefined;

  test("the bound workspace wins", () => {
    expect(proposerOf("/r/ws1", "/r", { OVERBRIDGE_TAB: "@root" }, () => "ws1")).toBe("ws1");
  });

  test("the orchestrator tab proposes under its own name, from the root folder", () => {
    expect(proposerOf("/r", "/r", { OVERBRIDGE_TAB: "@root" }, none)).toBe("@root");
  });

  test("OVERBRIDGE_TAB set outside the root names no one, so a workspace agent cannot pose as the orchestrator", () => {
    expect(proposerOf("/tmp", "/r", { OVERBRIDGE_TAB: "@root" }, none)).toBeUndefined();
  });

  test("a workspace name or an unknown tab does not make an orchestrator", () => {
    expect(proposerOf("/r", "/r", { OVERBRIDGE_TAB: "@root", OVERBRIDGE_NAME: "ws9" }, none)).toBeUndefined();
    expect(proposerOf("/r", "/r", { OVERBRIDGE_TAB: "@nope" }, none)).toBeUndefined();
    expect(proposerOf("/r", "/r", {}, none)).toBeUndefined();
  });
});

describe("adminOf", () => {
  test("an orchestration tab is never admin, even when the admin check doubts", () => {
    expect(adminOf("@root", () => true)).toBe(false);
    expect(adminOf("ws1", () => true)).toBe(true);
    expect(adminOf(undefined, () => true)).toBe(false);
  });
});
