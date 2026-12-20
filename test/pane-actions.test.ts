import { describe, expect, test } from "bun:test";
import type { Sent } from "../src/action-client";
import { forwardApp, forwardButtonRun, forwardFitHeights, forwardPr, forwardReadyStack, forwardWatchToggle, type Outcome } from "../src/pane-actions";

const harness = (sent: Sent) => {
  const calls: { action: string; args: unknown; human: boolean | undefined }[] = [];
  const locals: string[][] = [];
  const deps = {
    send: async (action: string, args: Record<string, unknown>, o?: { human?: boolean }) => {
      calls.push({ action, args, human: o?.human });

      return sent;
    },
    local: async (args: readonly string[]): Promise<Outcome> => {
      locals.push([...args]);

      return { ok: true, message: "ran here" };
    },
  };

  return { calls, locals, deps };
};

describe("pane actions", () => {
  test("a daemon answer is the message and nothing runs here", async () => {
    const h = harness({ kind: "done", ok: true, running: false, output: "PR #12 ready for review\n", error: "" });

    expect(await forwardPr("ready", "acme/app#12", "abc123", h.deps)).toEqual({ ok: true, message: "PR #12 ready for review" });
    expect(h.calls).toEqual([{ action: "pr-ready", args: { ref: "acme/app#12", head: "abc123" }, human: undefined }]);
    expect(h.locals).toEqual([]);
  });

  test("back to draft is its own daemon verb and runs `prs act draft` when no daemon answers", async () => {
    const h = harness({ kind: "unreachable" } as Sent);

    expect(await forwardPr("draft", "acme/app#12", undefined, h.deps)).toEqual({ ok: true, message: "ran here" });
    expect(h.calls).toEqual([{ action: "pr-draft", args: { ref: "acme/app#12" }, human: undefined }]);
    expect(h.locals).toEqual([["prs", "act", "draft", "acme/app#12"]]);
  });

  test("a custom button goes by id, never as shell text, and runs `top run` when no daemon answers", async () => {
    const h = harness({ kind: "unreachable" } as Sent);

    expect(await forwardButtonRun("w1", "app", "deploy", h.deps)).toEqual({ ok: true, message: "ran here" });
    expect(h.calls).toEqual([{ action: "button-run", args: { workspace: "w1", repo: "app", id: "deploy" }, human: true }]);
    expect(h.locals).toEqual([["top", "run", "deploy", "--ws", "w1", "--repo", "app"]]);
  });

  test("a merge is a human action and carries the head the person saw", async () => {
    const h = harness({ kind: "done", ok: false, running: false, output: "", error: "PR #12 is behind\n" });

    expect(await forwardPr("merge", "acme/app#12", "abc123", h.deps)).toEqual({ ok: false, message: "PR #12 is behind" });
    expect(h.calls).toEqual([{ action: "pr-merge", args: { ref: "acme/app#12", head: "abc123" }, human: true }]);
  });

  test("each action names its daemon verb and arguments", async () => {
    const h = harness({ kind: "done", ok: true, running: false, output: "ok\n", error: "" });
    await forwardApp("start", "w1", "app", "web", h.deps);
    await forwardApp("stop", "w1", "app", "web", h.deps);
    await forwardWatchToggle("acme/app#3", h.deps);

    expect(h.calls).toEqual([
      { action: "app-start", args: { workspace: "w1", id: "web", repo: "app" }, human: undefined },
      { action: "app-stop", args: { workspace: "w1", id: "web", repo: "app" }, human: undefined },
      { action: "watch-toggle", args: { ref: "acme/app#3" }, human: undefined },
    ]);
  });

  test("a height fit names the pane and rows, and runs `layout fit` when no daemon answers", async () => {
    const h = harness({ kind: "unreachable" } as Sent);

    expect(await forwardFitHeights("%7", 12, h.deps)).toEqual({ ok: true, message: "ran here" });
    expect(h.calls).toEqual([{ action: "fit-heights", args: { pane: "%7", rows: 12 }, human: undefined }]);
    expect(h.locals).toEqual([["layout", "fit", "%7", "12"]]);
  });

  test("a run still going counts as started; a bad head is never sent", async () => {
    const h = harness({ kind: "done", ok: false, running: true, output: "", error: "" });

    expect(await forwardApp("start", "w1", "app", "web", h.deps)).toEqual({ ok: true, message: "still running" });
    expect(await forwardPr("merge", "acme/app#1", "xyz", h.deps)).toEqual({ ok: false, message: "acme/app#1: the head is not a commit hash, not acting" });
    expect(h.calls.length).toBe(1);
  });

  test("a stack is readied bottom first and stops at the first failure", async () => {
    const h = harness({ kind: "done", ok: true, running: false, output: "ok\n", error: "" });

    expect(await forwardReadyStack("acme/app", [3, 4], { number: 4, head: "abc" }, h.deps)).toEqual({ ok: true, message: "2 PRs ready for review" });
    expect(h.calls.map((c) => c.args)).toEqual([{ ref: "acme/app#3" }, { ref: "acme/app#4", head: "abc" }]);
    const bad = harness({ kind: "refused", error: "no" });

    expect(await forwardReadyStack("acme/app", [3, 4], { number: 4 }, bad.deps)).toEqual({ ok: false, message: "refused: no" });
    expect(bad.calls.length).toBe(1);
  });

  test("a daemon call that throws is a failed message, not an unhandled rejection", async () => {
    const throwing = { send: async () => { throw new Error("socket exploded"); } };

    expect(await forwardPr("ready", "acme/app#1", undefined, throwing)).toEqual({ ok: false, message: "socket exploded" });
  });

  test("with no daemon the same command runs here", async () => {
    const h = harness({ kind: "unreachable" });

    expect(await forwardApp("stop", "w1", "app", "web", h.deps)).toEqual({ ok: true, message: "ran here" });
    expect(await forwardWatchToggle("acme/app#3", h.deps)).toEqual({ ok: true, message: "ran here" });
    expect(h.locals).toEqual([["app", "web", "stop", "--ws", "w1", "--repo", "app"], ["watch", "toggle", "acme/app#3"]]);
  });

  test.each([
    [{ kind: "refused", error: "pr-merge needs the human token" } as Sent, "refused: pr-merge needs the human token"],
    [{ kind: "indeterminate", why: "the daemon answered 500" } as Sent, "the daemon answered 500; it may have run, check before repeating"],
  ])("a refusal or an unsure answer is final: %p", async (sent, message) => {
    const h = harness(sent);

    expect(await forwardPr("ready", "acme/app#12", undefined, h.deps)).toEqual({ ok: false, message });
    expect(h.locals).toEqual([]);
  });
});
