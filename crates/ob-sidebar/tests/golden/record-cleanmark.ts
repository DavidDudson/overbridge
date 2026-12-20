// Records tests/golden/cleanmark.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-cleanmark.ts`.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { markLive, markText, readHeadSha } from "../../../../src/cleanup-mark";
import { metaDir } from "../../../../src/paths";
import { readLocalFacts } from "../../../../src/progress-facts";
import { next, pick } from "./record-entries";

const root = mkdtempSync(join(tmpdir(), "cleanmark-"));
process.env.OVERBRIDGE_ROOT = root;
const meta = metaDir();
mkdirSync(join(meta, "progress"), { recursive: true });
const A = "a".repeat(40);
const B = "b".repeat(64);
const SHAS = [A, B, "a".repeat(39), "a".repeat(65), "A".repeat(40), `${A}\n`, "xyz", ""];
const HEADS = [A, `${A}\n`, B, "a".repeat(39), "ref: refs/heads/main", "ref: refs/heads/main\n", "ref: ", "ref:refs/heads/main", "junk", ""];
const heads = Array.from({ length: 120 }, (_, index) => {
  const head = pick(HEADS);
  const loose = next(2) === 0 ? null : pick(SHAS);
  const packed = pick([null, `${A} refs/heads/main\n`, `# pack-refs\n${B} refs/heads/main\n^${A}\n`, `${A} refs/heads/other\n`, `${A} refs/heads/main`, `xyz refs/heads/main\n`, ""]);
  const wt = join(root, `wt${index}`);
  const gitdir = join(root, `gd${index}`);

  mkdirSync(join(gitdir, "refs", "heads"), { recursive: true });
  mkdirSync(wt, { recursive: true });
  writeFileSync(join(wt, ".git"), `gitdir: ${gitdir}\n`);
  writeFileSync(join(gitdir, "HEAD"), head);

  if (loose !== null) writeFileSync(join(gitdir, "refs", "heads", "main"), loose);

  if (packed !== null) writeFileSync(join(gitdir, "packed-refs"), packed);

  return { head, loose, packed, sha: readHeadSha(wt) ?? null };
});
const REPOS = ["app", "lib", "docs"];
const live = Array.from({ length: 200 }, () => {
  const marked = Object.fromEntries(REPOS.filter(() => next(3) !== 0).map((repo) => [repo, pick([A, B])]));
  const repos = Object.fromEntries(REPOS.filter(() => next(4) !== 0).map((repo) => [repo, { sha: pick([A, B, undefined]), pr: next(3) === 0 }]));
  const mark = next(8) === 0 ? undefined : { heads: marked };

  return { heads: mark ? marked : null, repos: Object.fromEntries(Object.entries(repos).map(([repo, found]) => [repo, { sha: found.sha ?? null, pr: found.pr }])), live: markLive(mark, repos) };
});
const text = [
  ["why", []],
  ["why", ["#1"]],
  ["why", ["#1", "#2"]],
  ["", ["#3"]],
].map(([reason, items]) => ({ reason, items, text: markText({ reason, items } as never) }));
const REVIEWS = [{ at: 5, findings: 3 }, { at: 5, findings: 3, fixed: 2 }, { at: 5, findings: "3" }, { findings: 3 }, { at: 5 }, "x", null, { at: 5, findings: 3, fixed: "x" }, { at: 5.5, findings: 0, fixed: 0 }];
const reviews = REVIEWS.flatMap((review, index) => [{ review }, undefined].map((_, variant) => {
  const ws = `r${index}${variant}`;
  const raw = variant === 0 ? { v: 2, review } : { v: 2, review, checks: {} };

  writeFileSync(join(meta, "progress", `${ws}.json`), JSON.stringify(raw));

  return { raw, review: readLocalFacts(ws).review ?? null };
}));

rmSync(root, { recursive: true, force: true });
writeFileSync(new URL("./cleanmark.json", import.meta.url), `${JSON.stringify({ heads, live, text, reviews })}\n`);
