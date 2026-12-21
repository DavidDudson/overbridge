// Records crates/ob-work/tests/golden/local-review.json from the TypeScript local review pane:
//   bun run crates/ob-work/tests/golden/record-local-review.ts   (from the repo root, at a commit that still has src/local-review-pane.ts)
import { writeFileSync } from "node:fs";
import { changeRequest, type Chunk, chunksOf, ChunkKind, errorChunk } from "../../../../src/local-review-chunks";
import { chunkBodyHeight, chunkScreen, initialChunkUi, notesIn, stepChunks, type ChunkUi } from "../../../../src/local-review-chunk-ui";
import { renderLocalReview } from "../../../../src/local-review-view";
import type { LocalReviewRow } from "../../../../src/local-review";
import type { RiskMark } from "../../../../src/state";
import type { ViewerInput } from "../../../../src/viewer-input";

const NOW = Date.parse("2026-12-11T12:00:00Z");

const row = (ws: string, over: Partial<LocalReviewRow> = {}): LocalReviewRow => ({ ws, summary: "adds the lane", since: "2026-12-11T11:00:00Z", claims: ["app:feat/1-x"], iceboxed: false, risks: [], ...over });

const listCases = [
  { name: "empty", rows: [], selected: 0, offset: 0, height: 8, width: 90, message: "" },
  { name: "two rows", rows: [row("w1", { iceboxed: true }), row("w2", { summary: "", since: "2026-12-11T09:30:00Z", claims: ["app:a", "web:b"] })], selected: 1, offset: 0, height: 8, width: 70, message: "" },
  { name: "scrolled", rows: ["a", "b", "c", "d", "e"].map((w, i) => row("ws-" + w, { since: `2026-12-0${i + 1}T10:00:00Z` })), selected: 4, offset: 2, height: 7, width: 60, message: "thawing ws-e…" },
  { name: "error", rows: [row("w1")], selected: 0, offset: 0, height: 6, width: 50, message: "error: could not run overbridge thaw" },
  { name: "control and long", rows: [row("a-very-long-workspace-name-over-24", { summary: "ok\x1b]0;x\x07 " + "long ".repeat(30) })], selected: 0, offset: 0, height: 6, width: 40, message: "" },
].map((c) => ({ ...c, now: NOW, lines: renderLocalReview(c.rows, { selected: c.selected, offset: c.offset, height: c.height, width: c.width, message: c.message, now: NOW }) }));

const hunk = (file: string, n: number, start = 1, repo = "app"): Chunk => ({ repo, file, kind: ChunkKind.Hunk, header: `@@ -${start},${n} +${start},${n} @@`, lines: Array.from({ length: n }, (_, i) => (i % 3 === 0 ? `+line ${i + 1}` : i % 3 === 1 ? `-old ${i + 1}` : ` ctx ${i + 1}`)), newStart: start, newEnd: start + n - 1 });
const fileChunk: Chunk = { repo: "app", file: "img.png", kind: ChunkKind.File, header: "new file, binary", lines: [], newStart: 0, newEnd: 0 };
const chunks: Chunk[] = [hunk("a.ts", 3), hunk("a.ts", 10, 40), hunk("b.ts", 2), fileChunk];
const risks: RiskMark[] = [{ repo: "app", file: "b.ts", why: "touches auth" }, { repo: "app", file: "a.ts", lines: [40, 42], why: "core loop" }];

const K = (key: string): ViewerInput => ({ kind: "key", key });
const typed = (s: string) => [...s].map(K);

const reviewCases = [
  { name: "walk", chunks, risks, size: { rows: 12, cols: 70 }, inputs: [K("]"), K("j"), K("j"), K("pgdn"), K("pgup"), K("}"), K("}"), K("{"), K("G"), K("g"), K("["), K("q")] },
  { name: "scroll across chunks", chunks, risks, size: { rows: 8, cols: 60 }, inputs: [K("j"), K("j"), K("j"), K("j"), K("]"), K("k"), K("k"), { kind: "wheel", lines: 3 }, { kind: "wheel", lines: -3 }, K("end"), K("home")] },
  { name: "notes", chunks, risks, size: { rows: 12, cols: 70 }, inputs: [K("c"), ...typed("use a map"), K("enter"), K("y"), K("]"), K("c"), ...typed("xy"), K("backspace"), K("escape"), K("c"), ...typed("é ok"), K("enter"), K("s"), K("["), K("c"), K("enter"), K("s"), K("y")] },
  { name: "no risky", chunks: [hunk("a.ts", 3)], risks: [], size: { rows: 10, cols: 50 }, inputs: [K("}"), K("{"), K("s"), K("y"), K("r"), K("z")] },
  { name: "error chunk", chunks: [errorChunk("app", "could not diff app against origin/main: boom")], risks: [], size: { rows: 10, cols: 80 }, inputs: [K("c"), K("y"), K("r"), K("q")] },
  { name: "empty", chunks: [], risks: [], size: { rows: 10, cols: 60 }, inputs: [K("j"), K("]"), K("c"), K("y"), K("s")] },
  { name: "one row body", chunks, risks, size: { rows: 6, cols: 40 }, inputs: [K("pgdn"), K("pgdn"), K("pgdn")] },
].map((c) => {
  const head = { ws: "parked", summary: "adds the lane" };
  let ui: ChunkUi = initialChunkUi();
  let notice = "";
  const steps = c.inputs.map((input) => {
    const ctx = { chunks: c.chunks, risks: c.risks };
    const step = stepChunks(ui, input, { ...ctx, height: chunkBodyHeight(ui, ctx, head, c.size.rows) });
    ui = step.state;
    notice = step.notice ?? "";

    return { input, action: step.action, notice, notes: notesIn(ui, c.chunks).map((n) => [c.chunks.indexOf(n.chunk), n.note]), at: ui.at, top: ui.top, lines: chunkScreen(ui, { chunks: c.chunks, risks: c.risks }, head, c.size, notice) };
  });

  return { name: c.name, head, chunks: c.chunks, risks: c.risks, size: c.size, steps };
});

const mod = (path: string, body: string) => `diff --git a/${path} b/${path}\n${body}`;
const diffs = [
  { name: "modified two hunks", text: mod("a.ts", "index 1..2 100644\n--- a/a.ts\n+++ b/a.ts\n@@ -1,3 +1,4 @@ fn x\n a\n+b\n c\n d\n@@ -20 +21,2 @@\n-e\n+f\n+g\n") },
  { name: "new, deleted, renamed, binary, mode", text: [
    "diff --git a/n.ts b/n.ts\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/n.ts\n@@ -0,0 +1,2 @@\n+x\n+y\n",
    "diff --git a/d.ts b/d.ts\ndeleted file mode 100644\nindex 1..0\n--- a/d.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n",
    "diff --git a/o.ts b/p.ts\nsimilarity index 100%\nrename from o.ts\nrename to p.ts\n",
    "diff --git a/i.png b/i.png\nnew file mode 100644\nindex 0..1\nBinary files /dev/null and b/i.png differ\n",
    "diff --git a/s.sh b/s.sh\nold mode 100644\nnew mode 100755\n",
  ].join("") },
  { name: "empty", text: "" },
].map((d) => ({ ...d, chunks: chunksOf("app", d.text) }));

const asks = (idx: number[], notes: string[]) => idx.map((i, n) => ({ chunk: chunks[i]!, note: notes[n]! }));
const requests = [
  { name: "one hunk", notes: asks([1], ["use a map"]) },
  { name: "two with a file", notes: asks([0, 3], ["rename it", "drop the image"]) },
  { name: "control characters", notes: asks([2], ["a\nb\tc"]) },
].map((r) => ({ name: r.name, notes: r.notes.map((n) => ({ chunk: n.chunk, note: n.note })), text: changeRequest(r.notes) }));

writeFileSync(new URL("./local-review.json", import.meta.url), JSON.stringify({ now: NOW, list: listCases, review: reviewCases, diffs, requests }, null, 1) + "\n");
