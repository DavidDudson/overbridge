import { describe, expect, test } from "bun:test";
import { prSyncCommand } from "../src/pr-sync-cmd";
import { type PrSyncDeps, type PrSyncOptions, Progress, prSync } from "../src/pr-sync";
import { Status, type SyncResult } from "../src/sync-main";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const bad = (stderr: string): RunResult => ({ ok: false, code: 1, stdout: "", stderr });
const opts = (over: Partial<PrSyncOptions> = {}): PrSyncOptions => ({ rebase: false, continue: false, noPush: false, repo: "app", ...over });

/** git answers by its first words; `ahead` is what `rev-list @{u}..HEAD` counts, undefined when there is no upstream. */
function fake(over: { sync?: SyncResult; ahead?: number | undefined; progress?: Progress; unmerged?: string[]; push?: RunResult; commit?: RunResult } = {}) {
  const calls: string[][] = [];

  const deps: PrSyncDeps = {
    sync: () => over.sync ?? { status: Status.Merged, defaultBranch: "main", behind: 2 },
    inProgress: () => over.progress,
    status: async () => ({ ok: true, next: { action: "wait" } }),
    git: (args) => {
      calls.push(args);
      const line = args.join(" ");

      if (line.startsWith("rev-parse --abbrev-ref")) return "ahead" in over && over.ahead === undefined ? bad("no upstream") : ok("origin/feat");

      if (line.startsWith("rev-list")) return ok(String(over.ahead ?? 1));

      if (line.startsWith("diff --name-only")) return ok((over.unmerged ?? []).join("\n"));

      if (args[0] === "push") return over.push ?? ok();

      return over.commit ?? ok();
    },
  };

  return { deps, pushes: () => calls.filter((c) => c[0] === "push") };
}

describe("prSync", () => {
  test("a rerun without --continue while a merge is open points at --continue", async () => {
    const f = fake({ sync: { status: Status.Refused, defaultBranch: "main", reason: "a merge or rebase is already in progress: finish or abort it first" }, progress: Progress.Merge });

    expect(await prSync(opts(), f.deps)).toMatchObject({ ok: false, step: "continue", next: expect.stringContaining("--continue") });
  });

  test("merges, pushes and returns the status snapshot", async () => {
    const f = fake();
    const r = await prSync(opts(), f.deps);
    expect(r).toMatchObject({ ok: true, pushed: true, sync: { status: "merged", behind: 2 }, status: { next: { action: "wait" } } });
    expect(f.pushes()).toEqual([["push"]]);
  });

  test("a current, pushed branch does nothing and says so", async () => {
    const f = fake({ sync: { status: Status.Current, defaultBranch: "main", behind: 0 }, ahead: 0 });
    const r = await prSync(opts(), f.deps);
    expect(r).toMatchObject({ ok: true, pushed: false, done: ["sync-main: current", "push: already up to date"] });
    expect(f.pushes()).toEqual([]);
  });

  test("a rebase pushes with a lease even when nothing is ahead", async () => {
    const f = fake({ sync: { status: Status.Rebased, defaultBranch: "main", behind: 1, backup: "feat-pre-rebase-backup" }, ahead: 0 });
    const r = await prSync(opts({ rebase: true }), f.deps);
    expect(r).toMatchObject({ ok: true, pushed: true, sync: { backup: "feat-pre-rebase-backup" } });
    expect(f.pushes()).toEqual([["push", "--force-with-lease"]]);
  });

  test("a branch with no remote yet is pushed with -u", async () => {
    const f = fake({ ahead: undefined });

    await prSync(opts(), f.deps);
    expect(f.pushes()).toEqual([["push", "-u", "origin", "HEAD"]]);
  });

  test("--no-push leaves the push to the caller", async () => {
    const f = fake();
    const r = await prSync(opts({ noPush: true }), f.deps);
    expect(r).toMatchObject({ ok: true, pushed: false });
    expect(f.pushes()).toEqual([]);
  });

  test("a conflict stops with the files and the continue command", async () => {
    const f = fake({ sync: { status: Status.Conflict, defaultBranch: "main", behind: 1, files: ["a.ts", "b.ts"] } });
    const r = await prSync(opts({ rebase: true }), f.deps);
    expect(r).toMatchObject({ ok: false, step: "conflict", files: ["a.ts", "b.ts"] });
    expect(r).toMatchObject({ next: expect.stringContaining("overbridge pr sync app --rebase --continue") });
    expect(f.pushes()).toEqual([]);
  });

  test("a stacked branch is sent to stack sync", async () => {
    const f = fake({ sync: { status: Status.Refused, defaultBranch: "main", reason: "the branch is in a gh stack: use gh stack sync" } });
    expect(await prSync(opts(), f.deps)).toMatchObject({ ok: false, step: "sync", next: "overbridge stack sync" });
  });

  test("a failed push is a failure that keeps what was done", async () => {
    const f = fake({ push: bad("rejected") });
    expect(await prSync(opts(), f.deps)).toMatchObject({ ok: false, step: "push", error: "rejected", done: ["sync-main: merged (2 behind)"] });
  });

  test("--continue with files still unmerged stops again", async () => {
    const f = fake({ progress: Progress.Merge, unmerged: ["a.ts"] });
    expect(await prSync(opts({ continue: true }), f.deps)).toMatchObject({ ok: false, step: "conflict", files: ["a.ts"] });
  });

  test("--continue with nothing in progress says so", async () => {
    expect(await prSync(opts({ continue: true }), fake().deps)).toMatchObject({ ok: false, step: "continue" });
  });

  test("--continue finishes a merge and pushes without a lease", async () => {
    const f = fake({ progress: Progress.Merge });
    const r = await prSync(opts({ continue: true }), f.deps);
    expect(r).toMatchObject({ ok: true, pushed: true, done: ["continued the merge", "pushed"] });
    expect(f.pushes()).toEqual([["push"]]);
  });

  test("--continue finishes a rebase and pushes with a lease", async () => {
    const f = fake({ progress: Progress.Rebase });

    await prSync(opts({ continue: true }), f.deps);
    expect(f.pushes()).toEqual([["push", "--force-with-lease"]]);
  });

  test("a status that cannot be read does not hide the sync", async () => {
    const f = fake();

    f.deps.status = async () => {
      throw new Error("no bundle");
    };

    expect(await prSync(opts(), f.deps)).toMatchObject({ ok: true, pushed: true, statusError: "no bundle" });
  });
});

describe("prSyncCommand", () => {
  test("prints one JSON line and exits 0, also when the target cannot be resolved", async () => {
    const lines: string[] = [];

    const code = await prSyncCommand(
      () => {
        throw new Error("no PR recorded");
      },
      { rebase: false, continue: false, noPush: false },
      "app",
      undefined,
      (l) => void lines.push(l),
    );

    expect(code).toBe(0);
    expect(JSON.parse(lines[0] ?? "")).toMatchObject({ ok: false, step: "target", error: "no PR recorded" });
  });
});
