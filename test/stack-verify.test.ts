import { describe, expect, test } from "bun:test";
import { Action, fetchArgs, fetchLower, verifyStack } from "../src/stack-verify";
import { gitFixture } from "./helpers/git-fixture";

/** `lower` on origin with one commit, and a local copy as `setup` leaves it. */
function world(setup: (f: ReturnType<typeof gitFixture>) => void) {
  const f = gitFixture();
  f.git(["checkout", "-q", "-b", "lower"]);
  f.commit("l.txt", "1\n");
  f.git(["push", "-q", "origin", "lower"]);
  setup(f);
  f.git(["fetch", "-q", "origin"]);
  // the head of the stack is checked out, never a lower branch
  f.git(["checkout", "-q", "main"]);

  return f;
}

const headAt = (f: ReturnType<typeof gitFixture>, ref: string) => f.git(["rev-parse", ref]).stdout;

describe("verifyStack", () => {
  test("a branch equal to origin is kept, and a push would drop nothing", () => {
    const f = world(() => {});
    const r = verifyStack((a) => f.git(a), ["lower"], false);
    expect(r).toEqual({ ok: true, layers: [{ branch: "lower", action: Action.Keep, applied: false, drops: 0 }] });
  });

  test("a tag named like the branch does not stand in for it", () => {
    const f = world((x) => {
      x.commit("l2.txt", "2\n", x.other);
      x.git(["fetch", "-q"], x.other);
      x.git(["checkout", "-q", "-b", "lower", "origin/lower"], x.other);
      x.commit("l2.txt", "2\n", x.other);
      x.git(["push", "-q", "origin", "lower"], x.other);
      x.git(["fetch", "-q", "origin"]);
      x.git(["tag", "lower", "origin/lower"]);
    });

    const r = verifyStack((a) => f.git(a), ["lower"], false);
    expect(r.layers[0]).toMatchObject({ action: Action.FastForward, stop: expect.stringContaining("behind origin") });
    expect(verifyStack((a) => f.git(a), ["lower"], true).ok).toBe(true);
    expect(headAt(f, "refs/heads/lower")).toBe(headAt(f, "refs/remotes/origin/lower"));
  });

  test("a branch ahead of origin is kept: unpushed local work", () => {
    const f = world((x) => x.commit("l2.txt", "2\n"));
    expect(verifyStack((a) => f.git(a), ["lower"], false).layers[0]?.action).toBe(Action.Keep);
  });

  test("a branch behind origin stops until --fix, which moves it to origin", () => {
    const f = world((x) => {
      x.commit("l2.txt", "2\n", x.other);
      x.git(["fetch", "-q"], x.other);
      x.git(["checkout", "-q", "-b", "lower", "origin/lower"], x.other);
      x.commit("l2.txt", "2\n", x.other);
      x.git(["push", "-q", "origin", "lower"], x.other);
    });

    const dry = verifyStack((a) => f.git(a), ["lower"], false);
    expect(dry.ok).toBe(false);
    expect(dry.layers[0]).toMatchObject({ action: Action.FastForward, stop: "lower is behind origin: run with --fix" });
    const fixed = verifyStack((a) => f.git(a), ["lower"], true);
    expect(fixed).toMatchObject({ ok: true, layers: [{ action: Action.FastForward, applied: true, drops: 0 }] });
    expect(headAt(f, "lower")).toBe(headAt(f, "origin/lower"));
  });

  test("--fix reports a lower branch another worktree holds instead of claiming it moved", () => {
    const f = world((x) => {
      x.commit("l2.txt", "2\n", x.other);
      x.git(["fetch", "-q"], x.other);
      x.git(["checkout", "-q", "-b", "lower", "origin/lower"], x.other);
      x.commit("l2.txt", "2\n", x.other);
      x.git(["push", "-q", "origin", "lower"], x.other);
    });

    expect(f.git(["worktree", "add", `${f.dir}-held`, "lower"]).ok).toBe(true);
    const r = verifyStack((a) => f.git(a), ["lower"], true);
    expect(r.ok).toBe(false);
    expect(r.layers[0]).toMatchObject({ applied: false, stop: expect.stringContaining("could not be moved") });
  });

});

describe("verifyStack with a missing, unpushed or diverged branch", () => {
  test("a branch with no local copy is created from origin with --fix", () => {
    const f = world((x) => {
      x.git(["checkout", "-q", "main"]);
      x.git(["branch", "-D", "lower"]);
    });

    expect(verifyStack((a) => f.git(a), ["lower"], false).layers[0]).toMatchObject({ action: Action.Create, stop: expect.stringContaining("missing locally") });
    expect(verifyStack((a) => f.git(a), ["lower"], true).ok).toBe(true);
    expect(headAt(f, "lower")).toBe(headAt(f, "origin/lower"));
  });

  test("a branch not on origin has nothing to lose", () => {
    const f = world((x) => x.git(["checkout", "-q", "-b", "fresh"]));
    expect(verifyStack((a) => f.git(a), ["fresh"], false).layers).toEqual([{ branch: "fresh", action: Action.NotPushed, applied: false, drops: 0 }]);
  });

  test("diverged branches stop, and the layers above are not judged", () => {
    const f = world((x) => {
      x.git(["checkout", "-q", "lower"]);
      x.git(["reset", "-q", "--hard", "HEAD~1"]);
      x.commit("mine.txt", "x\n");
    });

    const r = verifyStack((a) => f.git(a), ["lower", "other-layer"], true);
    expect(r.ok).toBe(false);
    expect(r.layers).toHaveLength(1);
    expect(r.layers[0]).toMatchObject({ action: Action.Diverged, stop: expect.stringContaining("diverged") });
  });

  test("diverged: a rewrite that kept every patch reports 0 drops, one that lost work reports them", () => {
    const rewritten = world((x) => {
      // same patch, new commit id: as after `gh stack rebase`
      x.git(["checkout", "-q", "lower"]);
      x.git(["commit", "-q", "--amend", "--no-edit", "--date", "2020-01-01T00:00:00"]);
    });

    expect(verifyStack((a) => rewritten.git(a), ["lower"], false).layers[0]).toMatchObject({ action: Action.Diverged, drops: 0 });

    const lost = world((x) => {
      x.git(["checkout", "-q", "lower"]);
      x.git(["reset", "-q", "--hard", "main"]);
      x.commit("z.txt", "z\n");
    });

    expect(verifyStack((a) => lost.git(a), ["lower"], false).layers[0]).toMatchObject({ action: Action.Diverged, drops: 1 });
  });
});

describe("fetchLower", () => {
  const res = (ok: boolean, stderr = "") => ({ ok, code: ok ? 0 : 128, stdout: "", stderr });

  test("fetches each branch into its own tracking ref", () => {
    const calls: string[][] = [];
    expect(fetchLower((a) => (calls.push(a), res(true)), ["a", "b"])).toBeUndefined();
    expect(calls).toEqual([fetchArgs("a"), fetchArgs("b")]);
    expect(fetchArgs("a")).toContain("+refs/heads/a:refs/remotes/origin/a");
  });

  test("a branch origin lacks is not pushed, any other failure stops", () => {
    expect(fetchLower(() => res(false, "fatal: couldn't find remote ref refs/heads/a"), ["a"])).toBeUndefined();
    expect(fetchLower(() => res(false, "fatal: unable to access"), ["a"])).toContain("could not fetch origin/a");
  });

  test("a real fetch works with a refspec limited to main", () => {
    const f = world((x) => x.git(["config", "remote.origin.fetch", "+refs/heads/main:refs/remotes/origin/main"]));
    f.git(["update-ref", "-d", "refs/remotes/origin/lower"]);
    expect(fetchLower((a) => f.git(a), ["lower", "nope"])).toBeUndefined();
    expect(f.git(["rev-parse", "--verify", "refs/remotes/origin/lower"]).ok).toBe(true);
  });
});
