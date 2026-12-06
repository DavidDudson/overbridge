import { describe, expect, test } from "bun:test";
import { type StackSyncDeps, stackSync, type SyncLayer } from "../src/stack-sync";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const bad = (stderr: string): RunResult => ({ ok: false, code: 1, stdout: "", stderr });
const LAYERS: SyncLayer[] = [{ branch: "a", pr: 1 }, { branch: "b", pr: 2 }];

/** `results` answers `gh stack <first word>` in turn; `rebasing` says whether a rebase is open before each call. */
function fake(over: { layers?: SyncLayer[]; verify?: { ok: boolean; why: string }; gh?: Record<string, RunResult>; rebasing?: boolean[]; unmerged?: string[]; recordFails?: boolean } = {}) {
  const calls: string[] = [];
  const rebasing = [...(over.rebasing ?? [])];

  const deps: StackSyncDeps = {
    layers: () => over.layers ?? LAYERS,
    verify: (branches) => (calls.push("verify " + branches.join(",")), over.verify ?? { ok: true, why: "" }),
    gh: (args) => (calls.push("gh " + args.join(" ")), over.gh?.[args[0] ?? ""] ?? ok()),
    git: () => ok((over.unmerged ?? []).join("\n")),
    rebasing: () => rebasing.shift() ?? false,
    record: () => {
      calls.push("record");

      if (over.recordFails) throw new Error("no claim");
    },
  };

  return { deps, calls };
}

describe("stackSync", () => {
  test("verifies every layer, syncs and records", () => {
    const f = fake();

    expect(stackSync(false, f.deps)).toEqual({ ok: true, done: ["verified 2 layer(s)", "synced", "recorded"], layers: LAYERS });
    expect(f.calls).toEqual(["verify a,b", "gh sync", "record"]);
  });

  test("a branch that is not stacked is sent to sync-main", () => {
    expect(stackSync(false, fake({ layers: [{ branch: "a" }] }).deps)).toMatchObject({ ok: false, step: "stack", next: "overbridge sync-main" });
  });

  test("a layer that does not line up with origin stops before any rebase", () => {
    const f = fake({ verify: { ok: false, why: "a: diverged" } });

    expect(stackSync(false, f.deps)).toMatchObject({ ok: false, step: "verify", error: "a: diverged" });
    expect(f.calls).toEqual(["verify a,b"]);
  });

  test("a conflict leaves the rebase in place and names the files and branch", () => {
    const f = fake({ gh: { sync: bad("rebase conflict detected: run gh stack rebase"), rebase: bad("Resolve conflicts on b, then run gh stack rebase --continue") }, unmerged: ["x.ts"] });
    const r = stackSync(false, f.deps);

    expect(r).toMatchObject({ ok: false, step: "conflict", files: ["x.ts"], branch: "b" });
    expect(r).toMatchObject({ next: expect.stringContaining("overbridge stack sync --continue") });
    expect(f.calls).toEqual(["verify a,b", "gh sync", "gh rebase"]);
  });

  test("a sync failure that is not a conflict is reported as it is", () => {
    expect(stackSync(false, fake({ gh: { sync: bad("network down") } }).deps)).toMatchObject({ ok: false, step: "sync", error: "network down" });
  });

  test("a rebase already open is not started over", () => {
    expect(stackSync(false, fake({ rebasing: [true, true] }).deps)).toMatchObject({ ok: false, step: "sync", next: expect.stringContaining("--continue") });
  });

  test("--continue with nothing open, or files still unmerged, stops", () => {
    expect(stackSync(true, fake().deps)).toMatchObject({ ok: false, step: "continue" });
    expect(stackSync(true, fake({ rebasing: [true, true], unmerged: ["x.ts"] }).deps)).toMatchObject({ ok: false, step: "conflict", files: ["x.ts"] });
  });

  test("--continue finishes the rebase, pushes and records", () => {
    const f = fake({ rebasing: [true, true] });

    expect(stackSync(true, f.deps)).toMatchObject({ ok: true, done: ["rebase continued", "pushed", "recorded"] });
    expect(f.calls).toEqual(["gh rebase --continue", "gh push", "record"]);
  });

  test("a push that fails after the rebase names the safe retry", () => {
    expect(stackSync(true, fake({ rebasing: [true, true], gh: { push: bad("stale info") } }).deps)).toMatchObject({ ok: false, step: "push", error: "stale info" });
  });

  test("a claim that cannot record does not undo the sync", () => {
    expect(stackSync(false, fake({ recordFails: true }).deps)).toMatchObject({ ok: true, done: ["verified 2 layer(s)", "synced", "not recorded: no claim"] });
  });
});
