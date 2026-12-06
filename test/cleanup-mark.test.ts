import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { markLive, markText, parseItems, readHeadSha } from "../src/cleanup-mark";

const A = "a".repeat(40);
const B = "b".repeat(40);
const mark = { reason: "spike done", at: "2026-12-06T00:00:00.000Z", heads: { app: A, api: B } };

describe("markLive", () => {
  test("live while every repo is at its marked commit with no PR", () => {
    expect(markLive(mark, { app: { sha: A, pr: false }, api: { sha: B, pr: false } })).toBe(true);
  });

  test("a moved HEAD, a PR, a missing repo or no mark is stale", () => {
    expect(markLive(mark, { app: { sha: B, pr: false }, api: { sha: B, pr: false } })).toBe(false);
    expect(markLive(mark, { app: { sha: A, pr: true }, api: { sha: B, pr: false } })).toBe(false);
    expect(markLive(mark, { app: { sha: A, pr: false } })).toBe(false);
    expect(markLive(mark, { app: { sha: undefined, pr: false }, api: { sha: B, pr: false } })).toBe(false);
    expect(markLive(undefined, {})).toBe(false);
    expect(markLive({ ...mark, heads: {} }, {})).toBe(false);
  });
});

test("markText names the filed items", () => {
  expect(markText({ reason: "split" })).toBe("split");
  expect(markText({ reason: "split", items: ["#4", "#5"] })).toBe("split (filed #4, #5)");
});

test("parseItems drops blanks", () => {
  expect(parseItems(" #4, ,#5,")).toEqual(["#4", "#5"]);
  expect(parseItems(undefined)).toEqual([]);
});

describe("readHeadSha", () => {
  const worktree = (head: string, refs?: { loose?: [string, string]; packed?: string }) => {
    const dir = mkdtempSync(join(tmpdir(), "mark-"));
    const common = join(dir, "bare");
    const gitdir = join(common, "worktrees", "w");
    mkdirSync(gitdir, { recursive: true });
    writeFileSync(join(dir, ".git"), `gitdir: ${gitdir}\n`);
    writeFileSync(join(gitdir, "HEAD"), head + "\n");
    writeFileSync(join(gitdir, "commondir"), "../..\n");

    if (refs?.loose) {
      mkdirSync(join(common, "refs", "heads"), { recursive: true });
      writeFileSync(join(common, refs.loose[0]), refs.loose[1] + "\n");
    }

    if (refs?.packed) writeFileSync(join(common, "packed-refs"), refs.packed);

    return dir;
  };

  test("detached HEAD holds the id", () => {
    expect(readHeadSha(worktree(A))).toBe(A);
  });

  test("an attached HEAD follows a loose ref, then packed-refs", () => {
    expect(readHeadSha(worktree("ref: refs/heads/x", { loose: ["refs/heads/x", B] }))).toBe(B);
    expect(readHeadSha(worktree("ref: refs/heads/x", { packed: `# pack-refs\n${A} refs/heads/x\n` }))).toBe(A);
  });

  test("anything unreadable is undefined", () => {
    expect(readHeadSha(worktree("ref: refs/heads/gone"))).toBeUndefined();
    expect(readHeadSha(join(tmpdir(), "no-such-worktree"))).toBeUndefined();
  });
});
