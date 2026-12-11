import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { act, type ActDeps } from "../src/change-proposal-act";
import { applyDiff, editorCommand } from "../src/change-proposal-apply";
import { proposeCommand, type ProposeDeps, review } from "../src/change-proposal-cmd";
import { commentPatch } from "../src/change-proposal-comments";
import { openProposals, readBatch } from "../src/change-proposal-store";
import { Status } from "../src/change-proposal";
import { rowsOf } from "../src/comment-recommend";
import { isJsonObject, type JsonObject, parseJson } from "../src/json";
import { run } from "../src/util";

let tmp: string;
let repo: string;
let meta: string;

const git = (...args: string[]) => {
  const r = run(["git", "-C", repo, ...args]);

  if (!r.ok) throw new Error(r.stderr);

  return r.stdout;
};

const write = (file: string, text: string) => {
  mkdirSync(join(repo, file, ".."), { recursive: true });
  writeFileSync(join(repo, file), text);
};

const read = (file: string) => readFileSync(join(repo, file), "utf8");

beforeEach(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "propose-test-")));
  repo = join(tmp, "ws", "repo");
  meta = join(tmp, "meta");
  mkdirSync(repo, { recursive: true });
  run(["git", "-C", repo, "init", "-q"]);
  git("config", "user.email", "t@example.com");
  git("config", "user.name", "t");
  write("CLAUDE.md", "# Title\nbody\n");
  write("src/a.ts", "const a = 1;\nconst b = 2;\nconst c = 3;\nconst d = 4;\n");
  git("add", "-A");
  git("commit", "-qm", "init");
});

afterEach(() => rmSync(tmp, { recursive: true, force: true }));

const MD = "--- a/CLAUDE.md\n+++ b/CLAUDE.md\n@@ -1,2 +1,3 @@\n # Title\n+New rule.\n body\n";

let opened = 0;

const deps = (over: Partial<ProposeDeps> = {}): ProposeDeps => ({
  meta,
  ws: "w",
  cwd: repo,
  wsDir: join(tmp, "ws"),
  repoRoot: () => repo,
  apply: (dir, diff, mode) => applyDiff(dir, diff, mode),
  readFile: (p) => {
    try {
      return readFileSync(p, "utf8");
    } catch {
      return undefined;
    }
  },
  openReview: () => {
    opened++;

    return undefined;
  },
  alive: () => true,
  pid: 4242,
  now: () => Date.now(),
  sleep: async () => {},
  ...over,
});

const call = async (args: string[], d: ProposeDeps = deps()): Promise<{ code: number; out: JsonObject }> => {
  const lines: string[] = [];
  const spy = console.log;

  console.log = (s: string) => void lines.push(s);

  try {
    const code = await proposeCommand(args, d);

    const out = parseJson(lines.at(-1) ?? "{}");

    if (!isJsonObject(out)) throw new Error("the command printed no JSON object");

    return { code, out };
  } finally {
    console.log = spy;
  }
};

const actDeps = (over: Partial<ActDeps> = {}): ActDeps => ({ meta, ws: "w", apply: (d, p, m) => applyDiff(d, p, m), edit: () => undefined, alive: () => false, type: () => true, ...over });

describe("propose add", () => {
  test("accepts a rules change and stores it pending, without touching the file", async () => {
    const r = await call(["add", "--why", "the rule is missing", "--diff", MD]);

    expect(r).toMatchObject({ code: 0, out: { ok: true, id: 1, kind: "rules", pending: 1 } });
    expect(read("CLAUDE.md")).toBe("# Title\nbody\n");
    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ file: "CLAUDE.md", dir: repo, status: Status.Pending });
  });

  test("refuses a code change and says to make it directly", async () => {
    const r = await call(["add", "--why", "x", "--diff", "--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,2 +1,2 @@\n-const a = 1;\n+const a = 9;\n const b = 2;\n"]);

    expect(r.code).toBe(1);
    expect(String(r.out.error)).toContain("touches code");
    expect(readBatch(meta, "w").proposals).toHaveLength(0);
  });

  test("refuses a diff that does not apply and a missing reason", async () => {
    expect((await call(["add", "--why", "x", "--diff", MD.replace("# Title", "# Other")])).out.error).toContain("does not apply");
    await expect(call(["add", "--diff", MD])).rejects.toThrow("--why is required");
  });

  describe("outside a workspace", () => {
    const CODE = "--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,2 +1,2 @@\n-const a = 1;\n+const a = 9;\n const b = 2;\n";

    test("any change to a repo outside the workspace is a proposal, since the user approves it", async () => {
      const r = await call(["add", "--why", "x", "--diff", CODE], deps({ wsDir: join(tmp, "elsewhere") }));

      expect(r).toMatchObject({ code: 0, out: { ok: true, kind: "other" } });
      expect(read("src/a.ts")).toContain("const a = 1;");
    });

    test("with no workspace at all, a plain folder that is no repo takes a proposal", async () => {
      const dot = join(tmp, "dots");

      mkdirSync(dot);
      writeFileSync(join(dot, ".zshrc"), "alias a=b\n");

      const diff = "--- a/.zshrc\n+++ b/.zshrc\n@@ -1 +1,2 @@\n alias a=b\n+alias c=d\n";
      const d = deps({ wsDir: undefined, cwd: dot, repoRoot: () => undefined });
      const r = await call(["add", "--why", "x", "--diff", diff], d);

      expect(r).toMatchObject({ code: 0, out: { ok: true, kind: "other" } });
      expect(readBatch(meta, "w").proposals[0]).toMatchObject({ dir: dot, file: ".zshrc" });

      const approved = act({ meta, ws: "w", apply: (x, p, m) => applyDiff(x, p, m), edit: () => undefined, alive: () => false, type: () => true }, 1, 0, { kind: "approve" });

      expect(approved?.proposals[0]?.status).toBe(Status.Approved);
      expect(readFileSync(join(dot, ".zshrc"), "utf8")).toBe("alias a=b\nalias c=d\n");
    });

    test("--dir names the folder the diff is relative to", async () => {
      const r = await call(["add", "--why", "x", "--dir", repo, "--diff", MD], deps({ cwd: tmp, repoRoot: (c) => (c === repo ? repo : undefined) }));

      expect(r).toMatchObject({ code: 0, out: { ok: true, kind: "rules" } });
      expect(readBatch(meta, "w").proposals[0]).toMatchObject({ dir: repo });
    });
  });

  test("applied=true checks the diff is already in the tree", async () => {
    expect((await call(["add", "--why", "x", "--diff", MD, "--applied"])).out.error).toContain("not in the tree");

    write("CLAUDE.md", "# Title\nNew rule.\nbody\n");

    expect((await call(["add", "--why", "x", "--diff", MD, "--applied"])).code).toBe(0);
  });

  test("reads the diff from a patch file", async () => {
    write("change.patch", MD);

    expect((await call(["add", "--why", "x", "--patch", "change.patch"])).code).toBe(0);
  });
});

describe("approve, deny, edit", () => {
  const submit = async (applied = false) => {
    if (applied) write("CLAUDE.md", "# Title\nNew rule.\nbody\n");

    await call(["add", "--why", "x", "--diff", MD, ...(applied ? ["--applied"] : [])]);
  };

  test("approving applies the diff and lists the file to commit", async () => {
    await submit();
    act(actDeps(), 1, 0, { kind: "approve" });

    expect(read("CLAUDE.md")).toBe("# Title\nNew rule.\nbody\n");
    expect((await call(["status"])).out).toMatchObject({ done: true, approved: [1], commit: [{ dir: repo, files: ["CLAUDE.md"] }] });
  });

  test("a proposal stays open until it is decided", async () => {
    expect(openProposals(meta, "w")).toBe(0);
    await submit();
    expect(openProposals(meta, "w")).toBe(1);
    act(actDeps(), 1, 0, { kind: "approve" });
    expect(openProposals(meta, "w")).toBe(0);
  });

  test("denying a proposal that was not applied drops it", async () => {
    await submit();
    act(actDeps(), 1, 0, { kind: "deny" });

    expect(read("CLAUDE.md")).toBe("# Title\nbody\n");
    expect(readBatch(meta, "w").proposals[0]!.status).toBe(Status.Denied);
  });

  test("denying one already in the tree reverts it, approving keeps it", async () => {
    await submit(true);
    act(actDeps(), 1, 0, { kind: "deny" });

    expect(read("CLAUDE.md")).toBe("# Title\nbody\n");

    await submit(true);
    act(actDeps(), 2, 0, { kind: "approve" });

    expect(read("CLAUDE.md")).toBe("# Title\nNew rule.\nbody\n");
  });

  test("an apply failure keeps the proposal pending with the reason", async () => {
    await submit();
    write("CLAUDE.md", "# Changed under it\nbody\n");
    act(actDeps(), 1, 0, { kind: "approve" });

    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ status: Status.Pending });
    expect(readBatch(meta, "w").proposals[0]!.error).toBeTruthy();
  });

  test("edit applies, opens the editor at the change, and the user's version stands", async () => {
    await submit();

    const seen: [string, number][] = [];

    act(
      actDeps({
        edit: (abs, line) => {
          seen.push([abs, line]);
          writeFileSync(abs, "# Title\nMy own rule.\nbody\n");

          return undefined;
        },
      }),
      1,
      0,
      { kind: "edit" },
    );

    expect(seen).toEqual([[join(repo, "CLAUDE.md"), 2]]);
    expect(read("CLAUDE.md")).toBe("# Title\nMy own rule.\nbody\n");
    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ status: Status.Edited, applied: true });
  });

  test("an editor that fails leaves the proposal pending", async () => {
    await submit();
    act(actDeps({ edit: () => "no editor: set $VISUAL or $EDITOR" }), 1, 0, { kind: "edit" });

    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ status: Status.Pending, error: "no editor: set $VISUAL or $EDITOR", applied: true });
  });

  test("a decision on a proposal the agent revised meanwhile is ignored", async () => {
    await submit();
    await call(["update", "1", "--diff", MD]);
    act(actDeps(), 1, 0, { kind: "approve" });

    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ status: Status.Pending, rev: 1 });
    expect(read("CLAUDE.md")).toBe("# Title\nbody\n");
  });
});

describe("change: revise and re-present", () => {
  test("with a review call waiting, the note is returned to it, not typed", async () => {
    await call(["add", "--why", "x", "--diff", MD]);
    updateWaiter(1234);

    const typed: string[] = [];

    act(actDeps({ alive: (pid) => pid === 1234, type: (t) => (typed.push(t), true) }), 1, 0, { kind: "change", note: "make it shorter" });

    expect(typed).toEqual([]);
    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ status: Status.Changed, note: "make it shorter", reported: false });
  });

  test("with no review call waiting, the note is typed into the agent's pane", async () => {
    await call(["add", "--why", "x", "--diff", MD]);

    const typed: string[] = [];

    act(actDeps({ type: (t) => (typed.push(t), true) }), 1, 0, { kind: "change", note: "make it shorter" });

    expect(typed[0]).toContain("proposal 1 (CLAUDE.md)");
    expect(typed[0]).toContain("make it shorter");
    expect(readBatch(meta, "w").proposals[0]!.reported).toBe(true);
  });

  test("update re-presents the proposal as pending, with a new revision", async () => {
    await call(["add", "--why", "x", "--diff", MD]);
    act(actDeps(), 1, 0, { kind: "change", note: "shorter" });

    const r = await call(["update", "1", "--diff", MD.replace("New rule.", "Short."), "--why", "shorter now"]);

    expect(r).toMatchObject({ code: 0, out: { ok: true, id: 1, rev: 1 } });
    expect(readBatch(meta, "w").proposals[0]).toMatchObject({ status: Status.Pending, rev: 1, why: "shorter now" });
    expect(readBatch(meta, "w").proposals[0]).not.toHaveProperty("note");
  });

  test("update refuses a diff for another file and an unknown id", async () => {
    await call(["add", "--why", "x", "--diff", MD]);
    write("README.md", "hi\n");

    expect((await call(["update", "1", "--diff", "--- a/README.md\n+++ b/README.md\n@@ -1 +1,2 @@\n hi\n+there\n"])).out.error).toContain("is for CLAUDE.md");
    expect((await call(["update", "7", "--diff", MD])).out.error).toContain("no proposal 7");
  });
});

const updateWaiter = (pid: number) => {
  const file = join(meta, "propose", "w.json");

  writeFileSync(file, JSON.stringify({ ...readBatch(meta, "w"), waiter: pid }));
};

describe("review", () => {
  test("opens the pane once, returns when every proposal is decided, and says what to commit", async () => {
    await call(["add", "--why", "x", "--diff", MD]);
    opened = 0;

    let polls = 0;

    const d = deps({
      alive: () => true,
      sleep: async () => {
        if (++polls === 2) {
          updateUi(7);
          act(actDeps(), 1, 0, { kind: "approve" });
        }
      },
    });

    const r = await call(["review"], d);

    expect(opened).toBe(1);
    expect(r.out).toMatchObject({ ok: true, done: true, approved: [1], commit: [{ dir: repo, files: ["CLAUDE.md"] }] });
    expect(readBatch(meta, "w").waiter).toBeUndefined();
  });

  test("returns the note as soon as the user asks for a change, then picks up after the revision", async () => {
    await call(["add", "--why", "x", "--diff", MD]);

    const first = await call(["review"], deps({ sleep: async () => void act(actDeps({ alive: () => true }), 1, 0, { kind: "change", note: "shorter" }) }));

    expect(first.out).toMatchObject({ done: false, changed: [{ id: 1, file: "CLAUDE.md", note: "shorter" }] });
    expect(readBatch(meta, "w").proposals[0]!.reported).toBe(true);

    await call(["update", "1", "--diff", MD]);

    const second = await call(["review"], deps({ sleep: async () => void act(actDeps(), 1, 1, { kind: "deny" }) }));

    expect(second.out).toMatchObject({ done: true, denied: [1] });
  });

  test("reports a closed pane and a timeout, and refuses with nothing to review", async () => {
    expect((await call(["review"])).out.error).toContain("no proposals");

    await call(["add", "--why", "x", "--diff", MD]);

    let t = 0;

    const closed = await review(deps({ alive: () => false, now: () => (t += 20_000) }), 60);

    expect(closed).toMatchObject({ ok: true, value: { closed: true, done: false } });

    updateUi(7);

    t = 0;

    expect(await review(deps({ alive: () => true, now: () => (t += 40_000) }), 60)).toMatchObject({ ok: true, value: { timedOut: true } });
  });

  test("an already decided batch returns at once", async () => {
    await call(["add", "--why", "x", "--diff", MD]);
    act(actDeps(), 1, 0, { kind: "deny" });
    opened = 0;

    expect((await call(["review"])).out).toMatchObject({ done: true, denied: [1] });
    expect(opened).toBe(0);
  });
});

const updateUi = (pid: number) => writeFileSync(join(meta, "propose", "w.json"), JSON.stringify({ ...readBatch(meta, "w"), ui: pid }));

describe("add-comments", () => {
  test("turns each comment into a proposal that applies, two of them a line apart included", async () => {
    write("p.json", JSON.stringify([{ file: "src/a.ts", line: 2, text: "why b", why: "r1" }, { file: "src/a.ts", line: 3, text: "why c", why: "r2" }]));

    const r = await call(["add-comments", "p.json"]);

    expect(r).toMatchObject({ code: 0, out: { ok: true, ids: [1, 2] } });
    expect(readBatch(meta, "w").proposals.map((p) => p.kind)).toEqual(["comments", "comments"]);
    act(actDeps(), 1, 0, { kind: "approve" });
    act(actDeps(), 2, 0, { kind: "approve" });
    expect(read("src/a.ts")).toBe("const a = 1;\n// why b\nconst b = 2;\n// why c\nconst c = 3;\nconst d = 4;\n");
  });

  test("refuses a comment on a docs file", async () => {
    write("p.json", JSON.stringify([{ file: "README.md", line: 1, text: "x", why: "y" }]));

    expect((await call(["add-comments", "p.json"])).out.error).toBe("unusable proposals");
  });
});

describe("commentPatch", () => {
  const row = (line: number) => rowsOf([{ file: "a.ts", line, text: "note", why: "w" }]).rows[0]!;

  test("applies at the top, the middle and the end of a file with no trailing newline", () => {
    for (const [source, line] of [["a\nb\nc", 1], ["a\nb\nc\nd\ne\nf\ng\n", 4], ["a\nb\nc", 3]] as const) {
      write("a.ts", source);

      const patch = commentPatch(source, "a.ts", row(line));

      expect(applyDiff(repo, patch, "apply")).toBeUndefined();
      expect(read("a.ts").split("\n")[line - 1]).toBe("// note");
    }
  });
});

describe("editorCommand", () => {
  test("a terminal editor takes +line; a graphical one waits and goes to the line", () => {
    expect(editorCommand({ EDITOR: "nvim" }, "/r/f.md", 7)).toEqual(["nvim", "+7", "/r/f.md"]);
    expect(editorCommand({ VISUAL: "/usr/bin/code -n", EDITOR: "vi" }, "/r/f.md", 7)).toEqual(["/usr/bin/code", "-n", "--wait", "--goto", "/r/f.md:7"]);
    expect(editorCommand({ OVERBRIDGE_IDE: "zed", EDITOR: "vi" }, "/r/f.md", 7)).toEqual(["zed", "--wait", "/r/f.md:7"]);
    expect(editorCommand({ OVERBRIDGE_IDE: "vscode" }, "/r/f.md", 7)).toEqual(["code", "--wait", "--goto", "/r/f.md:7"]);
    expect(editorCommand({}, "/r/f.md", 7)).toBeUndefined();
  });
});
