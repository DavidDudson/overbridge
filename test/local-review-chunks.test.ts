import { describe, expect, test } from "bun:test";
import { changeRequest, ChunkKind, chunksOf, errorChunk, riskOf } from "../src/local-review-chunks";
import { loadChunks, type DiffDeps } from "../src/local-review-diff";

const DIFF = "diff --git a/src/a.ts b/src/a.ts\nindex 111..222 100644\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,3 +1,4 @@\n one\n+two\n three\n four\n@@ -20,2 +21,3 @@ function f() {\n x\n-y\n+y2\n+z\ndiff --git a/img.png b/img.png\nindex 333..444 100644\nBinary files a/img.png and b/img.png differ\ndiff --git a/old.ts b/new.ts\nsimilarity index 100%\nrename from old.ts\nrename to new.ts\n";

describe("chunksOf", () => {
  const chunks = chunksOf("app", DIFF);

  test("one chunk per hunk, in diff order, with the new-file range", () => {
    expect(chunks.map((c) => [c.file, c.kind, c.newStart, c.newEnd])).toEqual([
      ["src/a.ts", ChunkKind.Hunk, 1, 4],
      ["src/a.ts", ChunkKind.Hunk, 21, 23],
      ["img.png", ChunkKind.File, 0, 0],
      ["new.ts", ChunkKind.File, 0, 0],
    ]);
  });

  test("a hunk keeps its lines with their markers", () => {
    expect(chunks[1]!.lines).toEqual([" x", "-y", "+y2", "+z"]);
    expect(chunks[1]!.header).toBe("@@ -20,2 +21,3 @@ function f() {");
  });

  test("a file with no hunks says what changed", () => {
    expect(chunks[2]!.header).toContain("binary");
    expect(chunks[3]!.header).toBe("renamed from old.ts");
  });

  test("an empty diff has no chunks", () => {
    expect(chunksOf("app", "")).toEqual([]);
  });
});

describe("riskOf", () => {
  const [first, second] = chunksOf("app", DIFF);
  const mark = { repo: "app", file: "src/a.ts", why: "core" };

  test("a range overlapping the hunk's new lines marks it, one outside does not", () => {
    expect(riskOf(second!, [{ ...mark, lines: [23, 30] }])?.why).toBe("core");
    expect(riskOf(first!, [{ ...mark, lines: [23, 30] }])).toBeUndefined();
  });

  test("a range that ends on the hunk's first new line marks it; one line earlier does not", () => {
    expect(riskOf(second!, [{ ...mark, lines: [20, 21] }])).toBeDefined();
    expect(riskOf(second!, [{ ...mark, lines: [19, 20] }])).toBeUndefined();
  });

  test("a pure deletion, at the top of a file or with an omitted count, still has a line a mark can reach", () => {
    const text = "diff --git a/x.ts b/x.ts\n--- a/x.ts\n+++ b/x.ts\n@@ -1,2 +0,0 @@\n-a\n-b\n@@ -5,2 +4,0 @@\n-c\n-d\n@@ -9 +7 @@\n-e\n+f\n";
    const [top, mid, single] = chunksOf("app", text);
    expect([top!.newStart, top!.newEnd, mid!.newStart, mid!.newEnd, single!.newStart, single!.newEnd]).toEqual([1, 1, 4, 4, 7, 7]);
    expect(riskOf(top!, [{ repo: "app", file: "x.ts", lines: [1, 3], why: "gone" }])).toBeDefined();
  });

  test("a mark with no lines covers every hunk of the file", () => {
    expect(riskOf(first!, [mark])).toBeDefined();
    expect(riskOf(second!, [mark])).toBeDefined();
  });

  test("another repo or file never matches", () => {
    expect(riskOf(first!, [{ ...mark, repo: "lib" }, { ...mark, file: "src/b.ts" }])).toBeUndefined();
  });
});

describe("changeRequest", () => {
  const [, second, binary] = chunksOf("app", DIFF);

  test("names each chunk's place, its changed lines and the note, on one line", () => {
    const text = changeRequest([
      { chunk: second!, note: "rename y2" },
      { chunk: binary!, note: "drop the image\nplease" },
    ]);

    expect(text).not.toContain("\n");
    expect(text).toContain("(1) app/src/a.ts @@ -20,2 +21,3 @@ function f() { [-y | +y2 | +z]: rename y2");
    expect(text).toContain("(2) app/img.png: drop the image please");
    expect(text).toContain("local_review_ready");
  });
});

describe("loadChunks", () => {
  const deps = (over: Partial<DiffDeps> = {}): DiffDeps & { asked: string[] } => {
    const asked: string[] = [];

    return {
      asked,
      repos: () => ["app", "lib"],
      dir: (ws, repo) => `/ws/${ws}/${repo}`,
      base: (_dir, repo) => (repo === "lib" ? "feat/base" : "origin/main"),
      diff: (dir, base) => (asked.push(`${dir} ${base}`), { ok: true, text: dir.endsWith("app") ? DIFF : "" }),
      ...over,
    };
  };

  test("diffs each claimed repo against its own base", () => {
    const d = deps();
    const chunks = loadChunks("w1", d);
    expect(d.asked).toEqual(["/ws/w1/app origin/main", "/ws/w1/lib feat/base"]);
    expect(chunks).toHaveLength(4);
    expect(chunks.every((c) => c.repo === "app")).toBe(true);
  });

  test("a repo whose diff fails becomes one error chunk, and the rest still load", () => {
    const chunks = loadChunks("w1", deps({ diff: (dir) => (dir.endsWith("lib") ? { ok: false, text: "fatal: bad revision" } : { ok: true, text: DIFF }) }));
    expect(chunks.at(-1)).toEqual(errorChunk("lib", "could not diff lib against feat/base: fatal: bad revision"));
  });
});
