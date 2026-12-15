/**
 * The differential oracle for `crates/ob-turn`: runs the real TypeScript ring, title, cache, usage, context and transcript-offset code
 * over pinned and seeded cases and records what they return. `crates/ob-turn/tests/corpus.rs` replays the file and must produce the
 * same values. Regenerate with `just rust-turn-corpus` after a deliberate change to turn-snapshot.ts, turn-diff-cache.ts, usage.ts
 * or context-track.ts, together with the Rust port.
 */
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { parseContext } from "../src/context-track";
import type { JsonValue } from "../src/json";
import { focusedDiffArgs, writeCachedDiff } from "../src/turn-diff-cache";
import { endTurn, promptTitle, readTurnRing, startTurn, turnAt, type RingTurn } from "../src/turn-snapshot";
import { parseUsage, rememberContext, takeTranscript } from "../src/usage";

const T1 = "a".repeat(40);
const T2 = "b".repeat(40);
const T3 = "c".repeat(64);

function rng(seed: number): () => number {
  let a = seed >>> 0;

  return () => {
    a = (a + 0x6d2b79f5) >>> 0;

    let t = Math.imul(a ^ (a >>> 15), 1 | a);

    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;

    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

interface Asst {
  id?: string;
  model?: string;
  input?: number;
  out?: number;
  create?: number;
  read?: number;
  tools?: [string, string][];
  side?: boolean;
  session?: string;
  extra?: Record<string, JsonValue>;
}

const asst = (o: Asst = {}) => {
  const message: Record<string, JsonValue> = {};

  if (o.id) message.id = o.id;
  message.model = o.model ?? "claude-a";
  message.usage = { input_tokens: o.input ?? 1, output_tokens: o.out ?? 1, cache_creation_input_tokens: o.create ?? 0, cache_read_input_tokens: o.read ?? 0, ...o.extra };
  message.content = (o.tools ?? []).map(([id, name]) => ({ type: "tool_use", id, name }));

  return JSON.stringify({ type: "assistant", isSidechain: o.side ? true : undefined, sessionId: o.session || undefined, message });
};

const result = (...r: [string, JsonValue][]) => JSON.stringify({ type: "user", message: { content: r.map(([id, content]) => ({ type: "tool_result", tool_use_id: id, content })) } });
const prompt = (text: string) => JSON.stringify({ type: "user", message: { content: text } });
const attach = (attachment: JsonValue) => JSON.stringify({ type: "attachment", attachment });
const boundary = (trigger: string, preTokens: number) => JSON.stringify({ type: "system", subtype: "compact_boundary", compactMetadata: { trigger, preTokens } });

const PINNED: [string, string[]][] = [
  ["empty", []],
  ["garbage", ["not json", "{", '{"usage":', '"usage"']],
  ["one call", [asst({ id: "m1", input: 10, create: 100, read: 1000, out: 50 })]],
  ["streamed id counted once", [asst({ id: "m1", input: 1, out: 1 }), asst({ id: "m1", input: 2, out: 40, read: 500 })]],
  ["no id", [asst({ input: 3 }), asst({ input: 4 })]],
  ["synthetic", [asst({ id: "s", model: "<synthetic>" }), asst({ id: "m", model: "claude-b" })]],
  ["sidechain", [asst({ id: "m1", read: 100 }), asst({ id: "m2", side: true, read: 9000, session: "sub" }), asst({ id: "m3", read: 300, session: "main" })]],
  ["two models", [asst({ id: "a", model: "claude-a", read: 5 }), asst({ id: "b", model: "claude-b", read: 7 }), asst({ id: "c", model: "claude-a", read: 9 })]],
  ["details and server tools", [asst({ id: "m", extra: { output_tokens_details: { thinking_tokens: 12 }, cache_creation: { ephemeral_1h_input_tokens: 40 }, server_tool_use: { web_search_requests: 2, web_fetch_requests: 3 } } })]],
  ["compaction", [asst({ id: "a", read: 900 }), boundary("auto", 900), asst({ id: "b", side: true, read: 1 }), asst({ id: "c", create: 80, read: 20 })]],
  ["compaction only", [boundary("manual", 1234)]],
  ["compaction no metadata", [JSON.stringify({ type: "system", subtype: "compact_boundary" }), asst({ id: "x", input: 5 })]],
  ["boundary word in text", [JSON.stringify({ type: "assistant", message: { id: "q", model: "m", usage: { input_tokens: 1 }, content: [{ type: "text", text: "compact_boundary" }] } })]],
  ["non-assistant usage", [JSON.stringify({ type: "user", usage: { input_tokens: 5 } })]],
  ["fractional counts", [asst({ id: "f", input: 1.5, out: 0.25 })]],
];

const CONTEXT: [string, string[], number | undefined, string | undefined][] = [
  ["no calls", [prompt("hi")], undefined, undefined],
  ["one call", [asst({ id: "m1", read: 1000, out: 20 })], 900, undefined],
  ["tool chain", [asst({ id: "m1", read: 1000, out: 20, tools: [["t1", "Bash"]] }), result(["t1", "x".repeat(300)]), asst({ id: "m2", read: 1400, out: 30 })], 800, undefined],
  ["parallel by size", [asst({ id: "m1", read: 1000, out: 20, tools: [["a", "Read"], ["b", "Grep"], ["c", "Bash"]] }), result(["a", "x".repeat(700)], ["b", "y".repeat(200)], ["c", "z"]), asst({ id: "m2", read: 2000, out: 5 })], undefined, undefined],
  ["parallel no results", [asst({ id: "m1", read: 100, tools: [["a", "A"], ["b", "B"], ["c", "C"]] }), asst({ id: "m2", read: 400 })], undefined, undefined],
  ["streamed tools joined", [asst({ id: "m1", read: 50, tools: [["a", "Bash"]] }), asst({ id: "m1", read: 60, out: 9, tools: [["a", "Bash"], ["b", "Read"]] }), asst({ id: "m2", read: 500 })], undefined, undefined],
  ["bookkeeping line", [asst({ id: "m1", read: 50, tools: [["a", "Bash"]] }), asst({ input: 0, tools: [["r", "REPL"]] }), asst({ id: "m2", read: 90 })], undefined, undefined],
  ["compaction shrinks", [asst({ id: "m1", read: 10, out: 5 })], 900, undefined],
  ["sidechain skipped", [asst({ id: "m1", read: 10 }), asst({ id: "s", side: true, read: 5000 }), asst({ id: "m2", read: 30 })], undefined, undefined],
  ["synthetic skipped", [asst({ id: "m1", read: 10 }), asst({ id: "s", model: "<synthetic>", read: 5000 })], undefined, undefined],
  [
    "loads",
    [
      attach({ type: "instructions", files: [{ path: "/home/u/.claude/CLAUDE.md", content: "x".repeat(70) }, { path: "/other/AGENTS.md", content: { k: 1 } }, { content: "no path" }] }),
      attach({ type: "skill_listing", content: "s".repeat(35) }),
      attach({ type: "mcp_instructions_delta", added: ["x"] }),
      attach({ type: "agent_listing_delta", added: ["y"] }),
      attach({ type: "session_context", context: "c".repeat(10) }),
      attach({ type: "hook_additional_context", hookName: "PreToolUse:" + "n".repeat(60), content: "h".repeat(8) }),
      attach({ type: "hook_additional_context", content: ["a"] }),
      attach({ type: "ignored_kind", content: "zzz" }),
      asst({ id: "m1", read: 100, out: 10, tools: [["a", "Bash"], ["b", "Read"]] }),
      result(["a", "o".repeat(10)], ["b", "p".repeat(90)]),
      attach({ type: "nested_memory", path: "/home/u/repo/src/CLAUDE.md", content: { content: "n".repeat(350) } }),
      attach({ type: "nested_memory", path: "/p/q.md", content: "plain" }),
      prompt("next"),
      attach({ type: "skill_listing", content: "late" }),
      asst({ id: "m2", read: 700, out: 3 }),
    ],
    500,
    "/home/u",
  ],
  ["long path shortened", [attach({ type: "nested_memory", path: "/home/u/" + "d/".repeat(120) + "CLAUDE.md", content: "x" }), asst({ id: "m", read: 5 })], undefined, "/home/u"],
  ["unicode sizes", [attach({ type: "skill_listing", content: "日本語😀" }), asst({ id: "m", read: 5 }), result(["t", "😀😀😀"])], 0, undefined],
  ["result before call", [result(["t", "x"]), asst({ id: "m", read: 5, tools: [["t", "Bash"]] })], undefined, undefined],
];

const TITLES: (string | undefined)[] = [
  undefined,
  "",
  "   ",
  "fix the bug",
  "\n\n  first   line \t here \nsecond",
  "x".repeat(250),
  "日本語".repeat(80),
  "😀".repeat(150),
  "<task-notification><task-id>bx1</task-id><status>done</status><summary>Background  task\nfinished</summary></task-notification>",
  "  <task-notification>\n<status>failed</status><task-id>t9</task-id></task-notification>",
  "<task-notification><task-id>only</task-id></task-notification>",
  "<task-notification></task-notification>",
  "<task-notification><summary></summary></task-notification>",
  "<task-notification a=1><summary>one</summary></task-notification><task-notification><summary>two</summary></task-notification><task-notification>",
  "text before <task-notification><summary>s</summary></task-notification>",
  "<task-notifications><summary>s</summary>",
  "<task-notification><summary>" + "w".repeat(300) + "</summary></task-notification>",
];

const turn = (at: number, extra: Partial<RingTurn> = {}): RingTurn => ({ at, start: { r: T1 }, ...extra });

function ringCases() {
  const ring = [turn(100, { prompt: "a", end: { r: T2 }, endedAt: 150, files: [{ repo: "r", path: "x.ts", added: 3, deleted: 1 }] }), turn(200), turn(300, { prompt: "c" })];
  const many = Array.from({ length: 20 }, (_, i) => turn(1000 + i));

  return [
    { name: "start appends", out: startTurn(ring, 400, { r: T3 }, "next"), call: ["start", ring, 400, { r: T3 }, "next"] },
    { name: "start no prompt", out: startTurn(ring, 400, { r: T3 }), call: ["start", ring, 400, { r: T3 }, null] },
    { name: "start same at replaces", out: startTurn(ring, 200, { r: T3 }, "again"), call: ["start", ring, 200, { r: T3 }, "again"] },
    { name: "start on empty", out: startTurn([], 5, { r: T1, s: T2 }), call: ["start", [], 5, { r: T1, s: T2 }, null] },
    { name: "start drops oldest", out: startTurn(many, 5000, { r: T2 }, "p"), call: ["start", many, 5000, { r: T2 }, "p"] },
    { name: "end closes newest", out: endTurn(ring, { r: T2 }, { endedAt: 999, files: [] }), call: ["end", ring, { r: T2 }, { endedAt: 999, files: [] }] },
    { name: "end keeps closed", out: endTurn([ring[0]!], { r: T3 }, { endedAt: 5 }), call: ["end", [ring[0]!], { r: T3 }, { endedAt: 5 }] },
    { name: "end no extra", out: endTurn(ring, { r: T3 }), call: ["end", ring, { r: T3 }, {}] },
    { name: "end empty", out: endTurn([], { r: T3 }), call: ["end", [], { r: T3 }, {}] },
    ...[50, 100, 199, 200, 299, 301, 2000, 5000].map((ms) => ({ name: `at ${ms}`, out: turnAt(ring, ms) ?? null, call: ["at", ring, ms] })),
  ];
}

const RING_FILES: string[] = [
  "",
  "not json",
  "{}",
  "[]",
  JSON.stringify([{ at: 1, start: { r: T1 } }, { at: 2 }, { start: { r: T1 } }, 5, null, { at: 3, start: { r: "short", s: T2 } }]),
  JSON.stringify([{ at: 1, start: { r: T1 }, end: { r: "ZZ", s: T2 }, prompt: "", endedAt: 7, files: [{ repo: "r", path: "p", added: 1, deleted: 2 }, { repo: "r" }, 4] }]),
  JSON.stringify([{ at: 1, start: { r: T1 }, prompt: "kept", files: [] }, { at: "2", start: { r: T1 } }, { at: 3, start: { r: "A".repeat(40) } }]),
];

const CACHE: [string, string, number][] = [[T1, T2, 3], [T1, T2, 5], [T2, T1, 3], [T3, T1, 0], ["x", "y", 12]];

function offsetOf(meta: string): JsonValue {
  const dir = join(meta, "usage");
  const name = existsSync(dir) ? readdirSync(dir).find((f) => f.endsWith(".json")) : undefined;

  if (!name) return null;

  // SAFETY: takeTranscript writes the offset file as a JSON object, so the parsed value has that shape
  const { path: _path, ...rest } = JSON.parse(readFileSync(join(dir, name), "utf8")) as Record<string, JsonValue>;

  return { file: basename(name), ...rest };
}

type Op = { op: "write"; text?: string; line?: string; times?: number } | { op: "append"; text: string } | { op: "take" } | { op: "remember"; end: number };

const line = (n: number) => asst({ id: `m${n}`, read: n * 10 });

const TRANSCRIPTS: [string, Op[]][] = [
  ["fresh small read whole then incremental", [{ op: "write", text: [line(1), line(2), ""].join("\n") }, { op: "take" }, { op: "take" }, { op: "append", text: line(3) + "\n" }, { op: "take" }]],
  ["partial last line waits", [{ op: "write", text: line(1) + "\n" + line(2).slice(0, 20) }, { op: "take" }, { op: "append", text: line(2).slice(20) + "\n" }, { op: "take" }]],
  ["no newline at all", [{ op: "write", text: "abc" }, { op: "take" }, { op: "take" }]],
  ["carry kept across takes", [{ op: "write", text: line(1) + "\n" }, { op: "take" }, { op: "remember", end: 777 }, { op: "append", text: line(2) + "\n" }, { op: "take" }, { op: "take" }]],
  ["remember before first read is a no-op", [{ op: "remember", end: 5 }, { op: "write", text: line(1) + "\n" }, { op: "take" }]],
  ["shrunk transcript restarts and drops carry", [{ op: "write", text: line(1) + "\n" + line(2) + "\n" }, { op: "take" }, { op: "remember", end: 9 }, { op: "write", text: line(7) + "\n" }, { op: "take" }]],
  ["large unseen transcript is history", [{ op: "write", line: line(1), times: 4000 }, { op: "take" }, { op: "append", text: line(2) + "\n" }, { op: "take" }]],
  ["large rewrite skips and drops carry", [{ op: "write", line: line(1), times: 4000 }, { op: "take" }, { op: "remember", end: 3 }, { op: "append", text: line(2) + "\n" }, { op: "take" }, { op: "write", line: line(5), times: 3000 }, { op: "take" }, { op: "take" }]],
  ["multibyte lines", [{ op: "write", text: [asst({ id: "é", read: 1, model: "日本語" }), ""].join("\n") }, { op: "take" }, { op: "append", text: asst({ id: "😀", read: 2 }) + "\n" }, { op: "take" }]],
];

function runTranscript(ops: Op[]) {
  const dir = mkdtempSync(join(tmpdir(), "turn-corpus-"));
  const meta = join(dir, "meta");
  const file = join(dir, "t.jsonl");
  const out: JsonValue[] = [];

  mkdirSync(meta);

  try {
    for (const op of ops) {
      if (op.op === "write") writeFileSync(file, op.text ?? `${op.line}\n`.repeat(op.times ?? 1));
      else if (op.op === "append") appendFileSync(file, op.text);
      else if (op.op === "remember") {
        rememberContext(meta, "my ws/1", file, op.end);
        out.push({ saved: offsetOf(meta) });
      } else {
        const t = takeTranscript(meta, "my ws/1", file);

        out.push({ text: t?.text ?? null, carry: t?.carry ?? null, saved: offsetOf(meta) });
      }
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }

  return out;
}

/** Seeded random transcripts: streamed ids, tools, results, loads, sidechains, garbage. */
function randomTranscript(r: () => number): string[] {
  const pick = <T>(xs: T[]): T => xs[Math.floor(r() * xs.length)]!;
  const lines: string[] = [];
  let n = 0;

  for (let i = 0, len = 3 + Math.floor(r() * 14); i < len; i++) {
    const roll = r();

    if (roll < 0.45) {
      const tools: [string, string][] = Array.from({ length: Math.floor(r() * 3) }, () => [`t${n++}`, pick(["Bash", "Read", "Grep", "REPL", "Edit", ""])]);

      lines.push(asst({ id: r() < 0.15 ? undefined : `m${Math.floor(r() * 8)}`, model: pick(["claude-a", "claude-b", "<synthetic>"]), input: Math.floor(r() * 5), create: Math.floor(r() * 300), read: Math.floor(r() * 5000), out: Math.floor(r() * 200), tools, side: r() < 0.15, session: r() < 0.2 ? pick(["s1", "s2"]) : undefined }));
    } else if (roll < 0.7) {
      lines.push(result(...Array.from({ length: 1 + Math.floor(r() * 2) }, (): [string, JsonValue] => [`t${Math.floor(r() * (n + 1))}`, r() < 0.7 ? "r".repeat(Math.floor(r() * 400)) : [{ type: "text", text: "tt" }]])));
    } else if (roll < 0.82) {
      lines.push(attach(pick<JsonValue>([{ type: "skill_listing", content: "s".repeat(Math.floor(r() * 90)) }, { type: "nested_memory", path: `/home/u/p${Math.floor(r() * 3)}/CLAUDE.md`, content: "n".repeat(Math.floor(r() * 200)) }, { type: "hook_additional_context", hookName: "H", content: "c" }, { type: "session_context", context: "x" }])));
    } else if (roll < 0.88) lines.push(boundary(pick(["auto", "manual"]), Math.floor(r() * 9000)));
    else if (roll < 0.94) lines.push(prompt("go"));
    else lines.push(pick(["junk", "{\"type\":\"assistant\"", ""]));
  }

  return lines;
}

export function build() {
  const r = rng(7);
  const random = Array.from({ length: 60 }, (_, i) => ({ name: `random ${i}`, text: randomTranscript(r).join("\n"), prev: r() < 0.5 ? Math.floor(r() * 3000) : null }));
  const dir = mkdtempSync(join(tmpdir(), "turn-corpus-"));

  try {
    const rings = RING_FILES.map((text, i) => {
      const meta = join(dir, `m${i}`);

      mkdirSync(join(meta, "turn"), { recursive: true });
      writeFileSync(join(meta, "turn", "w.ring.json"), text);

      return { text, out: readTurnRing(meta, "w") };
    });

    const cache = CACHE.map(([base, target, context]) => {
      const meta = join(dir, `c${base.slice(0, 3)}${context}`);

      writeCachedDiff(meta, base, target, context, "d");

      return { base, target, context, key: readdirSync(join(meta, "turn-diff"))[0]!.replace(/\.diff$/, ""), args: focusedDiffArgs(context, base, target), argsNoTarget: focusedDiffArgs(context, base) };
    });

    return {
      usage: [...PINNED.map(([name, lines]) => ({ name, text: lines.join("\n") })), ...random].map((c) => ({ ...c, out: parseUsage(c.text) ?? null })),
      context: [
        ...CONTEXT.map(([name, lines, prev, home]) => ({ name, text: lines.join("\n"), prev: prev ?? null, home: home ?? null })),
        ...random.map(({ name, text, prev }, i) => ({ name, text, prev, home: "/home/u", ref: PINNED.length + i })),
      ].map((c) => {
        const { text, ...rest } = c;
        const out = parseContext(text, { prev: rest.prev ?? undefined, home: rest.home ?? undefined }) ?? null;

        // a random case names the usage case that holds its text instead of repeating it
        return "ref" in rest ? { ...rest, out } : { ...rest, text, out };
      }),
      title: TITLES.map((p) => ({ prompt: p ?? null, out: promptTitle(p) ?? null })),
      ringFiles: rings,
      ringOps: ringCases(),
      cache,
      transcripts: TRANSCRIPTS.map(([name, ops]) => ({ name, ops, out: runTranscript(ops) })),
    };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** One case per line, so a changed case shows as a one-line diff. */
export function render(corpus: ReturnType<typeof build>): string {
  const sections = Object.entries(corpus).map(([k, cases]) => `${JSON.stringify(k)}:[\n${cases.map((c) => JSON.stringify(c)).join(",\n")}\n]`);

  return `{\n${sections.join(",\n")}\n}\n`;
}

export const CORPUS_PATH = new URL("../proto/fixtures/turn/corpus.json", import.meta.url);

if (import.meta.main) {
  mkdirSync(new URL(".", CORPUS_PATH).pathname, { recursive: true });
  writeFileSync(CORPUS_PATH, render(build()));
}
