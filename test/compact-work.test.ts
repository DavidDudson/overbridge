import { describe, expect, test } from "bun:test";
import {
  bashChanges,
  type Call,
  ChangeKind,
  changedIn,
  cleanText,
  clockOf,
  collapsedParts,
  collapsedText,
  countUse,
  createReadFold,
  createTurnTracker,
  describeTurn,
  emptyTurn,
  errorOf,
  fenceLine,
  foldedTail,
  foldReadRow,
  gitEventsOf,
  groupLine,
  groupOutcome,
  isDiffFence,
  isPastTurn,
  isQuiet,
  linesOf,
  Outcome,
  outcomeOf,
  parseFenceDiff,
  readFoldKey,
  rowLine,
  rowOf,
  rowText,
  shownClock,
  Tone,
  ToolName,
  truncatePath,
  turnLine,
  usesText,
} from "../mods/compact-work/hooks/summary";

const CWD = "/repo";

/** A finished, successful call; a test overrides what it is about. */
const call = (tool: string, input: Call["input"] = {}, over: Partial<Call> = {}): Call => ({
  tool,
  input,
  output: undefined,
  isRunning: false,
  isErrored: false,
  isInterrupted: false,
  ...over,
});

const readOutput = (numLines: number, totalLines = numLines, startLine = 1) => ({
  type: "text",
  file: { filePath: "/repo/src/a.ts", content: "", numLines, startLine, totalLines },
});

type BashOutput = {
  stdout: string;
  stderr: string;
  interrupted: boolean;
  gitOperation?: object;
  bashEditDiff?: object;
  hiddenRunFailure?: string;
};

const bashOutput = (over: Partial<BashOutput> = {}): BashOutput => ({ stdout: "", stderr: "", interrupted: false, ...over });

describe("rowLine", () => {
  test("names a read file relative to the cwd with its line count", () => {
    const row = rowLine(call(ToolName.Read, { file_path: "/repo/src/a.ts" }, { output: readOutput(143) }), CWD);
    expect(row).toBe("Read  src/a.ts · 143 lines");
  });

  test("gives the range of a partial read", () => {
    const row = rowLine(call(ToolName.Read, { file_path: "/repo/a.ts" }, { output: readOutput(40, 400, 120) }), CWD);
    expect(row).toBe("Read  a.ts · L120-159 of 400");
  });

  test("prefers a Bash description and counts output lines", () => {
    const output = bashOutput({ stdout: "a\nb\n\nc\n" });
    const row = rowLine(call(ToolName.Bash, { command: "ls -la", description: "List files" }, { output }), CWD);
    expect(row).toBe("Bash  List files · 3 lines");
  });

  test("says when a command printed nothing", () => {
    expect(rowLine(call(ToolName.Bash, { command: "true" }, { output: bashOutput() }), CWD)).toBe("Bash  true · no output");
  });

  test("reports git work in place of output size", () => {
    const output = bashOutput({
      stdout: "x\ny",
      gitOperation: { commit: { sha: "1a2b3c4d5e", kind: "committed" }, push: { branch: "task/x" } },
    });

    expect(rowLine(call(ToolName.Bash, { command: "git commit" }, { output }), CWD)).toBe(
      "Bash  git commit · committed 1a2b3c4, pushed task/x",
    );
  });

  test("cuts a failure to its exit code and last line", () => {
    const output = "Exit code 1\n\x1b[31merror\x1b[0m: first\nTS2322: Type 'x' is not assignable";
    const row = rowLine(call(ToolName.Bash, { command: "tsc" }, { isErrored: true, output }), CWD);
    expect(row).toBe("Bash  tsc · exit 1 · TS2322: Type 'x' is not assignable");
  });

  test("counts grep matches by mode", () => {
    const content = call(ToolName.Grep, { pattern: "TODO" }, { output: { mode: "content", numFiles: 2, numLines: 5 } });
    const none = call(ToolName.Grep, { pattern: "nope" }, { output: { mode: "files_with_matches", numFiles: 0 } });
    expect(rowLine(content, CWD)).toBe("Grep  TODO · 5 lines in 2 files");
    expect(rowLine(none, CWD)).toBe("Grep  nope · no matches");
  });

  test("names an agent's type and what it took", () => {
    const output = { totalToolUseCount: 14, totalDurationMs: 123_000 };
    const row = rowLine(call(ToolName.Agent, { description: "Find callers", subagent_type: "Explore" }, { output }), CWD);
    expect(row).toBe("Agent  Find callers (Explore) · 14 tools, 2m 3s");
  });

  test("lists the tools a select query loads without their MCP prefix", () => {
    const input = { query: "select:mcp__sentry__search_issues,Read" };
    expect(rowLine(call(ToolName.ToolSearch, input, { output: { matches: ["a", "b"] } }), CWD)).toBe(
      "Load tools  search_issues, Read · 2 tools",
    );
  });

});

describe("rowLine, edits and files", () => {
  test("shows an edit's line counts", () => {
    const output = { filePath: "/repo/a.ts", structuredPatch: [{ lines: ["+x", "+y", "-z", " w"] }], originalFile: "" };
    expect(rowLine(call(ToolName.Edit, { file_path: "/repo/a.ts" }, { output }), CWD)).toBe("Update  a.ts +2/-1");
  });

  test("shows the answer to a question", () => {
    const input = { questions: [{ question: "Ship it?" }] };
    const output = { answers: { "Ship it?": "Yes" } };
    expect(rowLine(call(ToolName.AskUserQuestion, input, { output }), CWD)).toBe("Ask  Ship it? · Yes");
  });

  test("points 👁 at the file an edit changed", () => {
    const output = { filePath: "/repo/a.ts", structuredPatch: [], originalFile: "" };
    expect(rowOf(call(ToolName.Edit, { file_path: "/repo/a.ts" }, { output }), CWD)).toMatchObject({
      verb: "Update",
      tone: Tone.Change,
      focus: "/repo/a.ts",
    });
  });

  test("points 👁 at a file a shell command changed", () => {
    const output = bashOutput({ bashEditDiff: { files: [{ filePath: "/repo/b.ts", hunks: [] }], moreFiles: 0 } });
    expect(rowOf(call(ToolName.Bash, { command: "sd x y b.ts" }, { output }), CWD).focus).toBe("/repo/b.ts");
  });

  test("counts a created file's lines, less its trailing newline", () => {
    const output = { type: "create", filePath: "/repo/a.ts", content: "a\nb\n", structuredPatch: [] };
    expect(rowLine(call(ToolName.Write, { file_path: "/repo/a.ts" }, { output }), CWD)).toBe("Create  a.ts +2");
  });

  test("reads a Write over no original file as a create", () => {
    const output = { filePath: "/repo/a.ts", content: "a", originalFile: null, structuredPatch: [] };
    expect(rowLine(call(ToolName.Write, { file_path: "/repo/a.ts" }, { output }), CWD)).toBe("Create  a.ts +1");
  });

  test("prefers git's counts over the patch", () => {
    const output = { filePath: "/repo/a.ts", originalFile: "", structuredPatch: [{ lines: ["+x"] }], gitDiff: { additions: 5, deletions: 2 } };
    expect(rowLine(call(ToolName.Edit, { file_path: "/repo/a.ts" }, { output }), CWD)).toBe("Update  a.ts +5/-2");
  });

  test("names an edited file by its folder and file name only", () => {
    const output = { filePath: "/repo/src/deep/a.ts", structuredPatch: [], originalFile: "" };
    expect(rowLine(call(ToolName.Edit, { file_path: "/repo/src/deep/a.ts" }, { output }), CWD)).toBe("Update  deep/a.ts +0/-0");
  });

  test("names a REPL call in a group by its description, not its code", () => {
    const calls = [call(ToolName.Repl, { description: "Read the config", code: "const R = 1" })];
    expect(groupLine(calls)).toBe("Ran Read the config");
  });

  test("hides a REPL call that only starts a skill, unless it failed", () => {
    const code = "await tools.Skill({skill: 'overbridge:resolve-feedback', args: 'x'})";
    expect(isQuiet(call(ToolName.Repl, { code }))).toBe(true);
    expect(isQuiet(call(ToolName.Repl, { code }, { isErrored: true }))).toBe(false);
    expect(isQuiet(call(ToolName.Repl, { code: "await tools.Skill({skill: 'a'}); await $`ls`" }))).toBe(false);
  });

  test("gives no 👁 to an edit that failed", () => {
    const row = rowOf(call(ToolName.Edit, { file_path: "/repo/a.ts" }, { isErrored: true, output: "old_string not found" }), CWD);
    expect(row.focus).toBeUndefined();
    expect(rowText(row)).toBe("Update  a.ts · old_string not found");
  });

  test("marks an interrupted call", () => {
    expect(rowLine(call(ToolName.Bash, { command: "sleep 9" }, { isInterrupted: true }), CWD)).toBe("Bash  sleep 9 · interrupted");
  });
});

describe("turnLine", () => {
  test("adds the turn's tools, failures, files and git work to its duration", () => {
    const turn = { durationMs: 64_000, tools: 12, failed: 1, files: ["/repo/a.ts", "/repo/b.ts"], git: ["committed 1a2b3c4"] };
    expect(turnLine("Baked", turn)).toBe("Baked for 1m 4s · 12 tools · 1 failed · 2 files · committed 1a2b3c4");
  });

  test("is the plain duration for a turn with no tool calls", () => {
    expect(turnLine("Baked", { durationMs: 3_000, tools: 0, failed: 0, files: [], git: [] })).toBe("Baked for 3s");
  });
});

describe("isQuiet", () => {
  test.each([
    ["no output", undefined],
    ["the empty line", "(no pending events)"],
  ])("hides a Poll that came back empty (%s)", (_name, output) => {
    expect(isQuiet(call(ToolName.Poll, {}, { output }))).toBe(true);
  });

  test("keeps a Poll that delivered an event, so a command's result is not hidden", () => {
    expect(isQuiet(call(ToolName.Poll, {}, { output: '<event kind="repl-eval" eval="3">ok</event>' }))).toBe(false);
    expect(isQuiet(call(ToolName.Poll, {}, { output: { events: [{ kind: "repl-eval" }] } }))).toBe(false);
  });

  test("keeps the Run row of a script that runs a shell through tools.Bash", () => {
    expect(isQuiet(call(ToolName.Repl, { code: "await tools.Bash({command: 'just test'})" }))).toBe(false);
  });

  test("hides a Poll that went well, not one that failed", () => {
    expect(isQuiet(call(ToolName.Poll))).toBe(true);
    expect(isQuiet(call(ToolName.Poll, {}, { isErrored: true }))).toBe(false);
    expect(isQuiet(call(ToolName.Bash))).toBe(false);
  });
});

describe("outcomeOf", () => {
  test("warns on a run that hid a test failure behind exit 0", () => {
    expect(outcomeOf(call(ToolName.Bash, {}, { output: bashOutput({ hiddenRunFailure: "tests" }) }))).toBe(Outcome.Warn);
  });

  test("fails an errored or interrupted call", () => {
    expect(outcomeOf(call(ToolName.Bash, {}, { isErrored: true }))).toBe(Outcome.Failed);
    expect(outcomeOf(call(ToolName.Bash, {}, { isInterrupted: true }))).toBe(Outcome.Failed);
  });
});

describe("groupLine", () => {
  test("names what each tool touched, in first-use order", () => {
    const calls = [
      call(ToolName.Read, { file_path: "/repo/a.ts" }),
      call(ToolName.Grep, { pattern: "TODO" }),
      call(ToolName.Read, { file_path: "/repo/b.ts" }),
      call(ToolName.Read, { file_path: "/repo/c.ts" }),
      call(ToolName.Read, { file_path: "/repo/a.ts" }),
    ];

    expect(groupLine(calls)).toBe("Read a.ts, b.ts +1 · Grep TODO");
  });

  test("takes the worst outcome of its calls", () => {
    expect(groupOutcome([call(ToolName.Read), call(ToolName.Read, {}, { isErrored: true })])).toBe(Outcome.Failed);
    expect(groupOutcome([call(ToolName.Read, {}, { isRunning: true }), call(ToolName.Read)])).toBe(Outcome.Running);
  });
});

describe("bashChanges", () => {
  test("reads the files a command changed from its edit diff", () => {
    const result = {
      bashEditDiff: {
        files: [{ filePath: "/repo/a.ts", hunks: [{ lines: ["+1", "-2", "+3"] }] }],
        moreFiles: 1,
        changedFiles: ["/repo/a.ts", "/repo/gone.ts"],
        deletedFiles: ["/repo/gone.ts"],
      },
    };

    expect(bashChanges(result, CWD)).toEqual([
      { path: "/repo/a.ts", rel: "a.ts", kind: ChangeKind.Update, added: 2, removed: 1 },
      { path: "/repo/gone.ts", rel: "gone.ts", kind: ChangeKind.Delete, added: 0, removed: 0 },
    ]);
  });

  test.each(["unavailable", "skipped"])("gives nothing when the diff is %s", (flag) => {
    const diff = { files: [{ filePath: "/repo/a.ts", hunks: [{ lines: ["+x"] }] }], moreFiles: 0, changedFiles: ["/repo/a.ts"], [flag]: true };
    expect(bashChanges({ bashEditDiff: diff }, CWD)).toEqual([]);
  });

  test("resolves relative changed paths so a file is listed once", () => {
    const diff = { files: [{ filePath: "a.ts", hunks: [] }], moreFiles: 0, changedFiles: ["a.ts"], createdFiles: ["a.ts"] };
    expect(bashChanges({ bashEditDiff: diff }, CWD).map((c) => c.path)).toEqual(["/repo/a.ts"]);
  });
});

describe("diff fences", () => {
  const PATCH = [
    "diff --git a/src/a.ts b/src/a.ts",
    "--- a/src/a.ts",
    "+++ b/src/a.ts",
    "@@ -1,2 +1,2 @@",
    "-old",
    "+new",
    "+more",
    " same",
  ].join("\n");

  test("knows a diff by its tag or, untagged, by its shape", () => {
    expect(isDiffFence("diff", "anything")).toBe(true);
    expect(isDiffFence("", PATCH)).toBe(true);
    expect(isDiffFence("ts", PATCH)).toBe(false);
    expect(isDiffFence("", "--- not a diff")).toBe(false);
  });

  test("reads the files and line counts, not the headers", () => {
    expect(parseFenceDiff(PATCH)).toEqual({ files: ["src/a.ts"], added: 2, removed: 1 });
    expect(fenceLine(parseFenceDiff(PATCH)).text).toBe("Diff  a.ts +2/-1");
  });

  test("counts body lines that look like headers once a hunk has started", () => {
    const sql = ["--- a/q.sql", "+++ b/q.sql", "@@ -1 +1 @@", "--- note", "+++ x"].join("\n");
    expect(parseFenceDiff(sql)).toEqual({ files: ["q.sql"], added: 1, removed: 1 });
  });

  test("matches the files changed in this request", () => {
    const changed = [
      { path: "/repo/src/a.ts", rel: "src/a.ts", kind: ChangeKind.Update, added: 1, removed: 0 },
      { path: "/repo/b.ts", rel: "b.ts", kind: ChangeKind.Update, added: 1, removed: 0 },
    ];

    expect(changedIn(parseFenceDiff(PATCH), changed).map((c) => c.rel)).toEqual(["src/a.ts"]);
  });
});

describe("helpers", () => {
  test("truncatePath keeps the end, cut at a separator", () => {
    expect(truncatePath("aaaa/bbbb/cccc/dddd.ts", 14)).toBe("…/cccc/dddd.ts");
    expect(truncatePath("aaaa/bbbb/cccc/dddd.ts", 12)).toBe("…/dddd.ts");
    expect(truncatePath("short.ts", 14)).toBe("short.ts");
  });

  test("cleanText drops reminders, colour codes and error tags", () => {
    expect(cleanText("<tool_use_error>\x1b[1mbad<system-reminder>x</system-reminder></tool_use_error>")).toBe("bad");
  });

  test("errorOf reads stderr from an object output", () => {
    expect(errorOf({ stderr: "boom" })).toBe("boom");
  });

  test("gitEventsOf skips a PR action gh did not perform", () => {
    expect(gitEventsOf({ gitOperation: { pr: { number: 3, action: "merged", changed: false } } })).toEqual([]);
  });
});

describe("read fold", () => {
  const read = (lines = 1, content = "") =>
    call(ToolName.Read, { file_path: "/repo/src/a.ts" }, { output: { ...readOutput(lines), file: { ...readOutput(lines).file, content } } });

  const keyOf = (c: Call) => readFoldKey(c, rowOf(c, CWD));

  const drawn = (fold: ReturnType<typeof createReadFold>, id: string | undefined, c: Call) => foldReadRow(fold, id, c, rowOf(c, CWD));

  test("folds consecutive identical reads into the first row", () => {
    const fold = createReadFold();
    expect(fold.isRepeat("r1", keyOf(read()))).toBe(false);
    expect(fold.isRepeat("r2", keyOf(read()))).toBe(true);
    expect(fold.isRepeat("r3", keyOf(read()))).toBe(true);
    expect(fold.countOf("r1")).toBe(3);
    expect(foldedTail("1 line", fold.countOf("r1"))).toBe("1 line ×3");
  });

  test("a re-render keeps each row's first answer and its count", () => {
    const fold = createReadFold();
    fold.isRepeat("r1", keyOf(read()));
    fold.isRepeat("r2", keyOf(read()));
    fold.isRepeat("b", undefined);
    expect(fold.isRepeat("r1", keyOf(read()))).toBe(false);
    expect(fold.isRepeat("r2", keyOf(read()))).toBe(true);
    expect(fold.countOf("r1")).toBe(2);
  });

  test("a different read or another tool between them breaks the run", () => {
    const fold = createReadFold();
    fold.isRepeat("r1", keyOf(read()));
    expect(fold.isRepeat("r2", keyOf(read(2)))).toBe(false);
    expect(fold.isRepeat("b", keyOf(call(ToolName.Bash, { command: "ls" }, { output: bashOutput() })))).toBe(false);
    expect(fold.isRepeat("r3", keyOf(read(2)))).toBe(false);
    expect(fold.countOf("r1")).toBe(1);
    expect(foldedTail("1 line", fold.countOf("r1"))).toBe("1 line");
  });

  test("a read whose content changed starts a new run", () => {
    const fold = createReadFold();
    fold.isRepeat("r1", keyOf(read(1, "10%")));
    expect(fold.isRepeat("r2", keyOf(read(1, "FAILED")))).toBe(false);
  });

  test("a failed read never folds", () => {
    const failed = call(ToolName.Read, { file_path: "/repo/src/a.ts" }, { isErrored: true, output: "boom" });
    expect(keyOf(failed)).toBeUndefined();
  });

  test("breakRun ends the run and keeps the old count", () => {
    const fold = createReadFold();
    fold.isRepeat("r1", keyOf(read()));
    fold.isRepeat("r1b", keyOf(read()));
    fold.breakRun();
    expect(fold.isRepeat("r2", keyOf(read()))).toBe(false);
    expect(fold.isRepeat("r3", keyOf(read()))).toBe(true);
    expect(fold.countOf("r1")).toBe(2);
    expect(fold.countOf("r2")).toBe(2);
  });

  test("a read drawn running first still folds once it finishes", () => {
    const fold = createReadFold();
    const running = call(ToolName.Read, { file_path: "/repo/src/a.ts" }, { isRunning: true });
    expect(drawn(fold, "r1", running)).toBeDefined();
    expect(drawn(fold, "r1", read())?.tail).toBe("1 line");
    expect(drawn(fold, "r2", running)).toBeDefined();
    expect(drawn(fold, "r2", read())).toBeUndefined();
    expect(drawn(fold, "r1", read())?.tail).toBe("1 line ×2");
  });

  test("a row with no id never folds", () => {
    const fold = createReadFold();
    drawn(fold, undefined, read());
    expect(drawn(fold, undefined, read())).toBeDefined();
  });
});

describe("clockOf", () => {
  test("reads as minutes and seconds under an hour", () => {
    expect(clockOf(42_000)).toBe("0:42");
    expect(clockOf(151_000)).toBe("2:31");
  });

  test("adds hours past an hour", () => {
    expect(clockOf(3_723_000)).toBe("1:02:03");
  });

  test("hides calls under a second and unknown ones", () => {
    expect(shownClock(400)).toBe("");
    expect(shownClock(undefined)).toBe("");
    expect(shownClock(1_000)).toBe("0:01");
  });
});

describe("usesText", () => {
  test("lists the most used tool first, ties by name", () => {
    const uses = [ToolName.Bash, ToolName.Read, ToolName.Read, ToolName.Grep].reduce(countUse, {});
    expect(usesText(uses)).toBe("Read ×2, Bash ×1, Grep ×1");
  });

  test("names an MCP tool without its server prefix", () => {
    expect(usesText(countUse({}, "mcp__overbridge__status"))).toBe("status ×1");
  });
});

describe("collapsedParts", () => {
  const summary = { ...emptyTurn(), durationMs: 151_000, uses: { [ToolName.Bash]: 10, [ToolName.Read]: 15 }, added: 10, removed: 20 };

  test("says what a turn used, its line counts and its time", () => {
    expect(collapsedText(collapsedParts("Baked", summary))).toBe("Read ×15, Bash ×10 +10/-20 2:31");
  });

  test("keeps failures and git work", () => {
    const busy = { ...summary, failed: 1, git: ["committed 1a2b3c4"] };
    expect(collapsedText(collapsedParts("Baked", busy))).toBe("Read ×15, Bash ×10 +10/-20 · 1 failed · committed 1a2b3c4 2:31");
  });

  test("falls back to the turn's word when it used no tools", () => {
    const quiet = { ...emptyTurn(), durationMs: 4_000 };
    expect(collapsedText(collapsedParts("Baked", quiet))).toBe("Baked 0:04");
  });

  test("reads a summary stored before uses and counts existed", () => {
    const old = { durationMs: 2_000, tools: 3, failed: 0, files: [], git: [] };
    expect(collapsedText(collapsedParts("Baked", old))).toBe("Baked 0:02");
  });
});

describe("linesOf", () => {
  test("sums the lines of every change", () => {
    const change = (added: number, removed: number) => ({ path: "/repo/a.ts", rel: "a.ts", kind: ChangeKind.Update, added, removed });
    expect(linesOf([change(3, 1), change(2, 4)])).toEqual({ added: 5, removed: 5 });
  });
});

describe("describeTurn", () => {
  test("keeps the first line of the prompt", () => {
    expect(describeTurn("fix the build\nand then ship it")).toBe("fix the build");
  });

  test("skips leading blank lines", () => {
    expect(describeTurn("\n\nfix the build")).toBe("fix the build");
  });
});

describe("createTurnTracker", () => {
  test("a prompt opens the next turn and the turn it starts keeps it", () => {
    const tracker = createTurnTracker();
    expect(tracker.onPrompt("p1")).toBe(true);
    expect(tracker.onTurnStart()).toBe(false);
    tracker.tag("tool1");
    expect([tracker.turnOf("p1"), tracker.turnOf("tool1"), tracker.current()]).toEqual([1, 1, 1]);
  });

  test("a turn with no prompt opens its own", () => {
    const tracker = createTurnTracker();
    tracker.onPrompt("p1");
    tracker.onTurnStart();
    expect(tracker.onTurnStart()).toBe(true);
    tracker.tag("reply2");
    expect(tracker.turnOf("reply2")).toBe(2);
  });

  test("rows of earlier turns are past, untagged rows never are", () => {
    const tracker = createTurnTracker();
    tracker.onPrompt("p1");
    tracker.onTurnStart();
    tracker.tag("reply1");
    tracker.onTurnEnd();
    tracker.onPrompt("p2");
    expect(isPastTurn(tracker.turnOf("reply1"), tracker.current())).toBe(true);
    expect(isPastTurn(tracker.turnOf("p2"), tracker.current())).toBe(false);
    expect(isPastTurn(tracker.turnOf("unknown"), tracker.current())).toBe(false);
  });

  test("a second tag keeps the first turn", () => {
    const tracker = createTurnTracker();
    tracker.onPrompt("p1");
    tracker.onTurnStart();
    tracker.tag("tool1");
    tracker.onPrompt("p2");
    tracker.tag("tool1");
    expect(tracker.turnOf("tool1")).toBe(1);
  });

  test("a second prompt before the turn starts joins the same turn", () => {
    const tracker = createTurnTracker();
    tracker.onPrompt("p1");
    expect(tracker.onPrompt("p2")).toBe(false);
    expect(tracker.onTurnStart()).toBe(false);
    expect([tracker.turnOf("p1"), tracker.turnOf("p2"), tracker.current()]).toEqual([1, 1, 1]);
  });

  test("a prompt typed while a turn runs waits for the next turn", () => {
    const tracker = createTurnTracker();
    tracker.onPrompt("p1");
    tracker.onTurnStart();
    tracker.tag("tool1");
    expect(tracker.onPrompt("p2")).toBe(false);
    tracker.tag("tool2");
    expect([tracker.current(), tracker.turnOf("tool2"), tracker.turnOf("p2")]).toEqual([1, 1, 2]);
    tracker.onTurnEnd();
    expect(tracker.onTurnStart()).toBe(true);
    expect(isPastTurn(tracker.turnOf("tool2"), tracker.current())).toBe(true);
    expect(isPastTurn(tracker.turnOf("p2"), tracker.current())).toBe(false);
  });

  test("a prompt appended just after its turn started belongs to that turn", () => {
    const tracker = createTurnTracker();
    expect(tracker.onTurnStart()).toBe(true);
    expect(tracker.onPrompt("p1")).toBe(false);
    tracker.tag("tool1");
    expect([tracker.turnOf("p1"), tracker.turnOf("tool1"), tracker.current()]).toEqual([1, 1, 1]);
  });

  test("resume never lowers the count", () => {
    const tracker = createTurnTracker();
    tracker.onPrompt("p1");
    tracker.onTurnStart();
    tracker.onTurnEnd();
    tracker.onPrompt("p2");
    tracker.resume(1);
    expect(tracker.current()).toBe(2);
  });

  test("resume carries the count on after a reload", () => {
    const tracker = createTurnTracker();
    tracker.resume(7);
    tracker.onPrompt("p8");
    expect(tracker.turnOf("p8")).toBe(8);
  });
});
