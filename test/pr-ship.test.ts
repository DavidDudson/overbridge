import { describe, expect, test } from "bun:test";
import { prShip, type ShipDeps, type ShipOptions, type ShipPr } from "../src/pr-ship";
import type { PreparedShip } from "../src/ship-prepare";
import { prepared } from "./helpers/prepared-ship";
import type { RunResult } from "../src/util";

const ok = (): RunResult => ({ ok: true, code: 0, stdout: "", stderr: "" });
const bad = (stderr: string): RunResult => ({ ok: false, code: 1, stdout: "", stderr });
const opts = (over: Partial<ShipOptions> = {}): ShipOptions => ({ repo: "app", ready: false, dryRun: false, title: "feat: x", bodyFile: "body.md", ...over });
const pr = (over: Partial<ShipPr> = {}): ShipPr => ({ number: 7, url: "https://github.com/o/app/pull/7", isDraft: true, baseRefName: "main", title: "feat: x", body: "the body", ...over });

/** A fake GitHub: `pr` is what `gh pr view` answers, and creating or editing changes it as GitHub would. */
function fake(over: { prepared?: Partial<PreparedShip>; reviewed?: boolean; existing?: ShipPr; push?: RunResult; created?: RunResult; dropsBody?: boolean; verify?: { ok: boolean; why: string }; recordFails?: boolean } = {}) {
  const calls: string[] = [];
  let current: ShipPr | undefined = over.existing;

  const deps: ShipDeps = {
    prepare: () => prepared(over.prepared),
    reviewed: () => over.reviewed ?? true,
    body: () => "the body",
    verifyStack: () => over.verify ?? { ok: true, why: "" },
    push: (stacked) => (calls.push(stacked ? "gh stack push" : "git push"), over.push ?? ok()),
    create: (a) => {
      calls.push("create " + (a.draft ? "draft" : "ready") + " base=" + String(a.base));
      current = pr({ isDraft: a.draft, title: a.title, body: over.dropsBody ? "" : a.body });

      return over.created ?? ok();
    },
    submit: () => (calls.push("submit"), (current = pr({ title: "auto", body: "auto" })), ok()),
    view: () => current,
    edit: (n, a) => {
      const keys = [a.title === undefined ? "" : "title", a.body === undefined ? "" : "body", a.base === undefined ? "" : "base"].filter(Boolean);

      calls.push("edit " + n + " " + keys.join(","));

      // a body GitHub drops never lands
      if (current && !over.dropsBody) current = { ...current, title: a.title ?? current.title, body: a.body ?? current.body };

      return ok();
    },
    ready: () => (calls.push("ready"), (current = current && { ...current, isDraft: false }), ok()),
    record: () => {
      calls.push("record");

      if (over.recordFails) throw new Error("no claim");
    },
    copilot: () => "requested",
    coderabbit: () => "skipped: the repo has no CodeRabbit config",
    artifact: () => void calls.push("artifact"),
    status: async () => ({ ok: true, next: { action: "wait" } }),
    audit: (good, _target, detail) => void calls.push("audit " + good + " " + detail),
  };

  return { deps, calls };
}

describe("prShip", () => {
  test("a claim that cannot record stops with the steps so far and names the retry", async () => {
    const r = await prShip(opts(), fake({ recordFails: true }).deps);

    expect(r).toMatchObject({ ok: false, step: "record", error: "no claim", next: "overbridge pr" });
    expect(r.steps.length).toBeGreaterThan(0);
  });

  test("pushes, opens a draft, records it, requests reviewers and returns the snapshot", async () => {
    const f = fake();
    const r = await prShip(opts(), f.deps);

    expect(r).toMatchObject({ ok: true, pr: { number: 7, draft: true, base: "main" }, status: { next: { action: "wait" } } });
    expect(f.calls.slice(0, 3)).toEqual(["git push", "create draft base=undefined", "record"]);
    expect(f.calls).toContain("artifact");
    expect(f.calls.at(-1)).toMatch(/^audit true /);
  });

  test("an existing PR is edited only for what changed, and a second run changes nothing", async () => {
    const f = fake({ existing: pr({ body: "old" }) });

    await prShip(opts(), f.deps);
    expect(f.calls).toContain("edit 7 body");
    f.calls.length = 0;
    await prShip(opts(), f.deps);
    expect(f.calls.some((c) => c.startsWith("edit"))).toBe(false);
  });

  test("a stack is verified, pushed with gh stack and submitted", async () => {
    const f = fake({ prepared: { stack: ["a", "b"], stackBase: "a" } });
    const r = await prShip(opts(), f.deps);

    expect(r).toMatchObject({ ok: true });
    expect(f.calls.slice(0, 2)).toEqual(["gh stack push", "submit"]);
    expect(f.calls).toContain("edit 7 title,body");
  });

  test("a stack that does not line up with origin is not pushed", async () => {
    const f = fake({ prepared: { stack: ["a", "b"], stackBase: "a" }, verify: { ok: false, why: "a: diverged" } });

    expect(await prShip(opts(), f.deps)).toMatchObject({ ok: false, step: "stack-verify", error: "a: diverged", next: "overbridge stack verify --fix" });
    expect(f.calls.some((c) => c.includes("push"))).toBe(false);
  });

  test("a tree with no review record is not pushed, unless the repo turned the panel off", async () => {
    const f = fake({ reviewed: false });

    expect(await prShip(opts(), f.deps)).toMatchObject({ ok: false, step: "review" });
    expect(f.calls.some((c) => c === "git push")).toBe(false);
    expect(await prShip(opts(), fake({ reviewed: false, prepared: { reviewShipPr: false } }).deps)).toMatchObject({ ok: true });
  });

  test("someone else's repo asks and never pushes", async () => {
    const f = fake({ prepared: { own: false, permission: "READ" } });

    expect(await prShip(opts(), f.deps)).toMatchObject({ ok: false, step: "ask" });
    expect(f.calls.filter((c) => !c.startsWith("audit"))).toEqual([]);
  });

  test("refusals before any write name their step", async () => {
    const stepOf = async (over: Partial<PreparedShip>, o: Partial<ShipOptions> = {}) => {
      const r = await prShip(opts(o), fake({ prepared: over }).deps);

      return r.ok ? "ok" : r.step;
    };

    expect(await stepOf({ dirty: true })).toBe("dirty");
    expect(await stepOf({ onDefault: true })).toBe("branch");
    expect(await stepOf({ claimed: false })).toBe("claim");
    expect(await stepOf({ claimed: false, stack: ["a", "b"], stackBase: "a" })).toBe("ok");
    expect(await stepOf({ ahead: [] })).toBe("nothing");
    expect(await stepOf({ errors: ["gh pr view failed"] })).toBe("prepare");
    expect(await stepOf({}, { title: undefined })).toBe("input");
  });

  test("a failed push stops before the PR", async () => {
    const f = fake({ push: bad("rejected") });

    expect(await prShip(opts(), f.deps)).toMatchObject({ ok: false, step: "push", error: "rejected" });
    expect(f.calls.some((c) => c.startsWith("create"))).toBe(false);
  });

  test("a body GitHub dropped is a failure, not a silent success", async () => {
    expect(await prShip(opts(), fake({ dropsBody: true }).deps)).toMatchObject({ ok: false, step: "readback" });
  });

  test("ready=true marks a draft ready", async () => {
    const f = fake({ existing: pr({ body: "the body" }) });

    expect(await prShip(opts({ ready: true }), f.deps)).toMatchObject({ ok: true, pr: { draft: false } });
  });

  test("dry-run lists what it would do and writes nothing", async () => {
    const f = fake();
    const r = await prShip(opts({ dryRun: true }), f.deps);

    expect(r).toMatchObject({ ok: true, dryRun: true });
    expect(f.calls).toEqual([]);
  });

  test("a failed refusal is audited as not ok", async () => {
    const f = fake({ prepared: { dirty: true } });

    await prShip(opts(), f.deps);
    expect(f.calls).toEqual(["audit false dirty: uncommitted changes"]);
  });
});
