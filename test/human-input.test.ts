import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { redactOutput } from "../src/request-redact";
import { claudeRecord, type ClaudeEvent, type ClaudeRecord, mergeSummaries, summarize } from "../src/history";
import { addHuman, bucketOf, emptyHuman, humanLines } from "../src/human-stats";
import { humanInputFile, KEEP_BYTES, MAX_BYTES, MAX_TEXT_CHARS, newestLines, parseHumanInput, readHumanInputs, recordHumanInput, searchHumanInputs, trimHumanInput } from "../src/human-input";
import { HUMAN_DEFAULT, humanFooter, listHuman, lengthBuckets, mergedAt, oneLine, renderHuman, wrap } from "../src/perf-human";
import { Action, Keyset, resolve } from "../src/keys";
import { VIEWS } from "../src/perf-views";
import { WATCH_MARKER } from "../src/watch-turn";

const strip = (s: string) => Bun.stripANSI(s);

let meta: string;

beforeEach(() => {
  meta = mkdtempSync(join(tmpdir(), "overbridge-human-"));
});

afterEach(() => rmSync(meta, { recursive: true, force: true }));

const ev = (at: number, event: ClaudeEvent, extra: Partial<ClaudeRecord> = {}): ClaudeRecord => ({ kind: "claude", at, event, ...extra });

describe("history record", () => {
  test("a prompt keeps its length, never its text", () => {
    const r = claudeRecord({ hook_event_name: "UserPromptSubmit", prompt: "hello there" }, 5);

    expect(r?.chars).toBe(11);
    expect(JSON.stringify(r)).not.toContain("hello");
    expect(r?.auto).toBeUndefined();
  });

  test("a watch task is marked automated", () => {
    expect(claudeRecord({ hook_event_name: "UserPromptSubmit", prompt: `${WATCH_MARKER} fix ci` })?.auto).toBe(true);
  });

  test("other events carry no length", () => {
    expect(claudeRecord({ hook_event_name: "Stop", prompt: "x" })?.chars).toBeUndefined();
  });
});

describe("fold", () => {
  test("counts prompts, lengths and buckets; automated prompts apart", () => {
    const s = summarize([
      ev(0, "UserPromptSubmit", { chars: 10 }),
      ev(1000, "Stop"),
      ev(2000, "UserPromptSubmit", { chars: 300 }),
      ev(3000, "Stop"),
      ev(4000, "UserPromptSubmit", { chars: 50, auto: true }),
      ev(5000, "Stop"),
      ev(6000, "UserPromptSubmit"),
    ]);

    expect(s.human.prompts).toBe(3);
    expect(s.human.auto).toBe(1);
    expect(s.human.measured).toBe(2);
    expect(s.human.chars).toBe(310);
    expect(s.human.maxChars).toBe(300);
    expect(s.human.buckets).toEqual([1, 0, 1, 0, 0]);
  });

  test("questions and permission prompts: asked, answered, declined", () => {
    const s = summarize([
      ev(0, "UserPromptSubmit", { chars: 1 }),
      ev(10, "PreToolUse", { tool: "AskUserQuestion", id: "q1" }),
      ev(20, "PostToolUse", { tool: "AskUserQuestion", id: "q1" }),
      ev(30, "PreToolUse", { tool: "AskUserQuestion", id: "q2" }),
      ev(40, "PostToolUseFailure", { tool: "AskUserQuestion", id: "q2" }),
      ev(50, "PreToolUse", { tool: "Bash", id: "b1" }),
      ev(60, "Notification", { ntype: "permission_prompt" }),
      ev(70, "PostToolUse", { tool: "Bash", id: "b1" }),
      ev(80, "PreToolUse", { tool: "Bash", id: "b2" }),
      ev(90, "Notification", { ntype: "permission_prompt" }),
      ev(100, "PostToolUseFailure", { tool: "Bash", id: "b2" }),
      ev(110, "PreToolUse", { tool: "AskUserQuestion", id: "q3" }),
      ev(120, "Stop"),
    ]);

    expect(s.human).toMatchObject({ questionsAsked: 3, questionsAnswered: 1, questionsDeclined: 1, permissionsAsked: 2, permissionsAnswered: 1, permissionsDeclined: 1 });
  });

  test("an idle notification is not a prompt for the user", () => {
    const s = summarize([ev(0, "UserPromptSubmit", { chars: 1 }), ev(5, "Notification", { ntype: "idle_prompt" })]);

    expect(s.human.permissionsAsked).toBe(0);
  });

  test("merging adds counts and keeps the longest; an older summary without human is fine", () => {
    const a = summarize([ev(0, "UserPromptSubmit", { chars: 5 })]);
    const b = summarize([ev(0, "UserPromptSubmit", { chars: 500 })]);
    const old = Object.assign(summarize([]), { human: undefined });
    const m = mergeSummaries([a, b, old]);

    expect(m.human.prompts).toBe(2);
    expect(m.human.chars).toBe(505);
    expect(m.human.maxChars).toBe(500);
    expect(addHuman(emptyHuman(), undefined)).toBeUndefined();
  });

  test("bucket edges", () => {
    expect([0, 20, 21, 100, 101, 500, 501, 2000, 2001].map(bucketOf)).toEqual([0, 0, 1, 1, 2, 2, 3, 3, 4]);
  });

  test("lines are empty with no involvement and describe it otherwise", () => {
    expect(humanLines(emptyHuman())).toEqual([]);
    const text = humanLines(summarize([ev(0, "UserPromptSubmit", { chars: 40 })]).human).join("\n");

    expect(text).toContain("1 prompt, 40 chars, mean 40, longest 40");
    expect(text).toContain("≤100 1");
  });
});

describe("text store", () => {
  test("records what was typed and reads it back newest first", () => {
    recordHumanInput(meta, "ws1", "first", "s1", 100);
    recordHumanInput(meta, "ws2", "second", undefined, 200);
    const rows = readHumanInputs(meta);

    expect(rows.map((r) => [r.ws, r.text, r.chars])).toEqual([["ws2", "second", 6], ["ws1", "first", 5]]);
    expect(rows[1]?.session).toBe("s1");
    expect(readHumanInputs(meta, 150).map((r) => r.text)).toEqual(["second"]);
  });

  test("skips the watch's tasks and empty prompts", () => {
    expect(recordHumanInput(meta, "ws", `${WATCH_MARKER} do it`)).toBe(false);
    expect(recordHumanInput(meta, "ws", "")).toBe(false);
    expect(recordHumanInput(meta, "ws", undefined)).toBe(false);
    expect(existsSync(humanInputFile(meta, "ws"))).toBe(false);
  });

  test("OVERBRIDGE_NO_HUMAN_TEXT stores nothing", () => {
    process.env.OVERBRIDGE_NO_HUMAN_TEXT = "1";

    try {
      expect(recordHumanInput(meta, "ws", "secret")).toBe(false);
    } finally {
      delete process.env.OVERBRIDGE_NO_HUMAN_TEXT;
    }
  });

  test("secrets are blanked before the text is stored; the length stays the real one", () => {
    const token = "ghp_" + "a".repeat(30);
    const prompt = `use ${token} and API_KEY=hunter2xyz and postgres://bob:pw123@db/x\nsecond line`;

    recordHumanInput(meta, "ws", prompt);
    const [row] = readHumanInputs(meta);

    expect(row?.text).not.toContain("ghp_");
    expect(row?.text).not.toContain("hunter2xyz");
    expect(row?.text).not.toContain("pw123");
    expect(row?.text).toContain("second line");
    expect(row?.chars).toBe(prompt.length);
    expect(readFileSync(humanInputFile(meta, "ws"), "utf8")).not.toContain("hunter2xyz");
  });

  test("redaction catches names that start with the keyword and stays fast on long dotted text", () => {
    expect(redactOutput("password=abc12345 TOKEN: xyz98765 .auth-token=abc12345")).not.toMatch(/abc12345|xyz98765/);
    const start = Date.now();

    redactOutput("a.".repeat(60_000));
    recordHumanInput(meta, "ws", "ab-".repeat(40_000));
    expect(Date.now() - start).toBeLessThan(1000);
  });

  test("a long prompt is cut but keeps its real length", () => {
    recordHumanInput(meta, "ws", "x".repeat(MAX_TEXT_CHARS + 50));
    const [row] = readHumanInputs(meta);

    expect(row?.text.length).toBe(MAX_TEXT_CHARS);
    expect(row?.chars).toBe(MAX_TEXT_CHARS + 50);
  });

  test("the file is private and a workspace name cannot escape the folder", () => {
    recordHumanInput(meta, "../evil", "hi");

    expect(humanInputFile(meta, "../evil").startsWith(join(meta, "human-input"))).toBe(true);
    expect(readHumanInputs(meta)).toHaveLength(1);
  });
});

describe("text store, retention and parsing", () => {
  test("retention keeps the newest lines once the file passes the cap", () => {
    const path = humanInputFile(meta, "ws");
    recordHumanInput(meta, "ws", "seed", undefined, 1);
    const line = (n: number) => JSON.stringify({ at: n, ws: "ws", chars: 100, text: "y".repeat(100) }) + "\n";
    writeFileSync(path, Array.from({ length: 40 }, (_, i) => line(i + 10)).join(""));

    expect(trimHumanInput(path, 2000, 1000)).toBe(true);
    const rows = readHumanInputs(meta);

    expect(rows.length).toBeGreaterThan(0);
    expect(rows.length).toBeLessThan(40);
    expect(rows[0]?.at).toBe(49);
    expect(readFileSync(path, "utf8").length).toBeLessThanOrEqual(1000);
    expect(trimHumanInput(path, 2000, 1000)).toBe(false);
    expect(KEEP_BYTES).toBeLessThan(MAX_BYTES);
  });

  test("newestLines drops from the front on a line boundary", () => {
    expect(newestLines("aaaa\nbbbb\ncccc\n", 11)).toBe("bbbb\ncccc\n");
    expect(newestLines("a\n", 10)).toBe("a\n");
  });

  test("terminal escapes in a stored prompt never reach the screen", () => {
    expect(oneLine("a\x1b]0;title\x07b\x9bc")).not.toMatch(/[\x00-\x08\x0b-\x1f\x7f-\x9f]/);
  });

  test("a question raised inside AskUserQuestion is not also a permission asked", () => {
    const s = summarize([
      ev(0, "UserPromptSubmit", { chars: 1 }),
      ev(10, "PreToolUse", { tool: "AskUserQuestion", id: "q" }),
      ev(15, "Notification", { ntype: "elicitation_dialog" }),
      ev(20, "PostToolUse", { tool: "AskUserQuestion", id: "q" }),
      ev(30, "Stop"),
    ]);

    expect(s.human).toMatchObject({ questionsAsked: 1, questionsAnswered: 1, permissionsAsked: 0 });
  });

  test("a bad line is skipped", () => {
    expect(parseHumanInput("not json")).toBeUndefined();
    expect(parseHumanInput('{"at":1,"ws":"w"}')).toBeUndefined();
    expect(parseHumanInput('{"at":1,"ws":"w","text":"t"}')?.chars).toBe(1);
  });

  test("search matches text or workspace, ignoring case", () => {
    const rows = [
      { at: 1, ws: "alpha", chars: 5, text: "Fix the Bug" },
      { at: 2, ws: "beta", chars: 3, text: "ship" },
    ];

    expect(searchHumanInputs(rows, "bug").map((r) => r.ws)).toEqual(["alpha"]);
    expect(searchHumanInputs(rows, "BETA").map((r) => r.ws)).toEqual(["beta"]);
    expect(searchHumanInputs(rows, " ")).toHaveLength(2);
  });
});

describe("the human view", () => {
  const rows = [
    { at: 3000, ws: "alpha", chars: 50, text: "newest message" },
    { at: 2000, ws: "beta", chars: 900, text: "a much longer message\nwith a line break" },
    { at: 1000, ws: "alpha", chars: 5, text: "oldest" },
  ];

  test("is in the view cycle and has the sort and search keys", () => {
    expect(VIEWS).toContain("human");
    expect(resolve(Keyset.perfHuman, "/")).toBe(Action.Filter);
    expect(resolve(Keyset.perfHuman, ">")).toBe(Action.SortNext);
    expect(resolve(Keyset.perfHuman, "S")).toBe(Action.SortDir);
  });

  test("lists newest first, sorts by length and filters by search", () => {
    expect(listHuman(rows, "").map((r) => r.text[0])).toEqual(["n", "a", "o"]);
    expect(listHuman(rows, "", { column: "chars", desc: true }).map((r) => r.chars)).toEqual([900, 50, 5]);
    expect(listHuman(rows, "alpha", HUMAN_DEFAULT).map((r) => r.chars)).toEqual([50, 5]);
  });

  test("renders a row per prompt with the selected text and totals", () => {
    const stats = summarize([ev(0, "UserPromptSubmit", { chars: 50 })]).human;
    const out = renderHuman(listHuman(rows, ""), { selected: 1, offset: 0 }, { height: 20, width: 100, windowLabel: "day", sort: HUMAN_DEFAULT }, { query: "", searching: false }, stats).map(strip).join("\n");

    expect(out).toContain("newest message");
    expect(out).toContain("text    a much longer message with a line break");
    expect(out).toContain("3 prompts");
    expect(out).toContain("≤20 1");
    expect(out).toContain("mean 50 max 50 chars");
  });

  test("says why it is empty, and shows the search being typed", () => {
    const empty = emptyHuman();

    expect(renderHuman([], { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "day", sort: HUMAN_DEFAULT }, { query: "", searching: false }, empty).map(strip).join("\n")).toContain("no input yet");
    const none = renderHuman([], { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "day", sort: HUMAN_DEFAULT }, { query: "zzz", searching: true }, empty).map(strip).join("\n");

    expect(none).toContain('nothing matches "zzz"');
    expect(none).toContain("search: zzz");
  });

  test("a frame is exactly the height asked for", () => {
    expect(renderHuman(listHuman(rows, ""), { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "day", sort: HUMAN_DEFAULT }, { query: "", searching: false }, emptyHuman())).toHaveLength(20);
  });

  test("the merged column sorts by when the workspace's work merged, never-merged last", () => {
    const read = (ws: string) => (ws === "a" ? [{ kind: "stage", at: 50, stage: "merged" }, { kind: "stage", at: 90, stage: "merged" }] : ws === "b" ? [{ kind: "stage", at: 70, stage: "merged" }, { kind: "stage", at: 99, stage: "pr" }] : []);

    expect([...mergedAt(read, ["a", "b", "c"])]).toEqual([["a", 90], ["b", 70]]);

    const withMerged = [
      { at: 1, ws: "c", chars: 1, text: "x" },
      { at: 2, ws: "a", chars: 1, text: "y", merged: 90 },
      { at: 3, ws: "b", chars: 1, text: "z", merged: 70 },
    ];

    expect(listHuman(withMerged, "", { column: "merged", desc: true }).map((r) => r.ws)).toEqual(["a", "b", "c"]);
    expect(listHuman(withMerged, "", { column: "merged", desc: false }).map((r) => r.ws)).toEqual(["b", "a", "c"]);
  });

  test("wrap cuts to the given lines with an ellipsis, and the footer and buckets read", () => {
    expect(wrap("abcdefghij", 4, 2)).toEqual(["abcd", "efg…"]);
    expect(wrap("abc", 4, 2)).toEqual(["abc"]);
    expect(lengthBuckets(rows)).toBe("≤20 1  ≤100 1  ≤500 0  ≤2000 1  >2000 0");
    expect(humanFooter(emptyHuman())).toContain("prompts 0");
  });
});
