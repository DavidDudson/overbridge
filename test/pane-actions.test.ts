import { describe, expect, test } from "bun:test";
import type { Sent } from "../src/action-client";
import { forwardApp, forwardPr, forwardWatchToggle, type Outcome } from "../src/pane-actions";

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

  test("a merge is a human action; a head that is not a commit hash is not sent", async () => {
    const h = harness({ kind: "done", ok: false, running: false, output: "", error: "PR #12 is behind\n" });

    expect(await forwardPr("merge", "acme/app#12", "--evil", h.deps)).toEqual({ ok: false, message: "PR #12 is behind" });
    expect(h.calls).toEqual([{ action: "pr-merge", args: { ref: "acme/app#12" }, human: true }]);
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
