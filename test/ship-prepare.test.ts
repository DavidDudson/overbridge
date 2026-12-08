import { describe, expect, test } from "bun:test";
import { type PrepareDeps, prepareShip } from "../src/ship-prepare";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const bad = (stderr = ""): RunResult => ({ ok: false, code: 1, stdout: "", stderr });
const NO_PR = "no pull requests found for branch";

function deps(over: { git?: Record<string, string>; gh?: Record<string, RunResult>; d?: Partial<PrepareDeps> } = {}): PrepareDeps {
  const git = new Map(Object.entries({ "branch --show-current": "feat/12-x", "status --porcelain": "", ...over.git }));
  const gh = new Map(Object.entries({ "repo view": ok("ADMIN"), "pr view": bad(NO_PR), ...over.gh }));

  const find = <T>(m: Map<string, T>, line: string): T | undefined => {
    const key = [...m.keys()].find((k) => line.startsWith(k));

    return key === undefined ? undefined : m.get(key);
  };

  return {
    git: (args) => ok(find(git, args.join(" ")) ?? ""),
    gh: (args) => find(gh, args.join(" ")) ?? bad(),
    repo: "app",
    defaultBranch: "main",
    claimedBranch: () => "feat/12-x",
    stackOf: () => undefined,
    itemFromBranch: () => "12",
    itemTitle: () => "Do the thing",
    itemLink: (id) => `https://example.test/${id}`,
    reviewShipPr: true,
    zeroComments: false,
    watch: true,
    viewer: () => "me",
    preCommit: () => undefined,
    ...over.d,
  };
}

describe("prepareShip watch", () => {
  const prOf = (login: string) => ok(JSON.stringify({ number: 5, url: "u", isDraft: true, baseRefName: "main", author: { login } }));

  test("watch is on for a PR not opened yet or your own, a stack layer included", () => {
    expect(prepareShip(deps()).watch).toBe(true);
    expect(prepareShip(deps({ gh: { "pr view": prOf("me") } })).watch).toBe(true);
    expect(prepareShip(deps({ d: { stackOf: () => ["feat/11-base", "feat/12-x"] } })).watch).toBe(true);
  });

  test("someone else's PR or watch.enabled off leave the PR unwatched", () => {
    expect(prepareShip(deps({ gh: { "pr view": prOf("alice") } })).watch).toBe(false);
    expect(prepareShip(deps({ d: { watch: false } })).watch).toBe(false);
  });
});

describe("prepareShip preCommit", () => {
  test("fills the hook's replacement with the base: origin/<default>, or the layer below on a stack", () => {
    const preCommit = (base: string) => `lint-staged --diff=${base}...HEAD`;
    expect(prepareShip(deps({ d: { preCommit } })).preCommit).toBe("lint-staged --diff=origin/main...HEAD");
    expect(prepareShip(deps({ d: { preCommit, stackOf: () => ["feat/11-base", "feat/12-x"] } })).preCommit).toBe("lint-staged --diff=feat/11-base...HEAD");
  });

  test("absent when commits run the hook", () => {
    expect("preCommit" in prepareShip(deps())).toBe(false);
  });
});

describe("prepareShip zeroComments", () => {
  test("reports the mode the caller resolved", () => {
    expect(prepareShip(deps()).zeroComments).toBe(false);
    expect(prepareShip(deps({ d: { zeroComments: true } })).zeroComments).toBe(true);
  });
});

describe("prepareShip", () => {
  test("a plain branch: claim, item, commits ahead of the default branch, no PR", () => {
    const p = prepareShip(deps({ git: { "log --format": "abc1234\tfeat: one\ndef5678\tfix: two" } }));

    expect(p).toEqual({
      repo: "app",
      branch: "feat/12-x",
      detached: false,
      onDefault: false,
      defaultBranch: "main",
      claimed: true,
      stack: null,
      stackBase: null,
      permission: "ADMIN",
      own: true,
      item: { id: "12", title: "Do the thing", url: "https://example.test/12" },
      ahead: [
        { sha: "abc1234", subject: "feat: one" },
        { sha: "def5678", subject: "fix: two" },
      ],
      dirty: false,
      pr: null,
      reviewShipPr: true,
      zeroComments: false,
      watch: true,
      errors: [],
    });
  });

  test("own is ADMIN only: MAINTAIN is not enough", () => {
    expect(prepareShip(deps({ gh: { "repo view": ok("MAINTAIN") } })).own).toBe(false);
    expect(prepareShip(deps({ gh: { "repo view": ok("WRITE") } })).permission).toBe("WRITE");
  });

  test("detached and default branch", () => {
    expect(prepareShip(deps({ git: { "branch --show-current": "" } }))).toMatchObject({ branch: null, detached: true, claimed: false, item: null });
    expect(prepareShip(deps({ git: { "branch --show-current": "main" } })).onDefault).toBe(true);
  });

  test("a stacked layer: the stack, its base layer and the commits since it", () => {
    const logged: string[] = [];
    const base = deps({ d: { stackOf: () => ["feat/10-a", "feat/12-x", "feat/13-y"] }, git: { "log --format": "aaa\tone" } });
    const git = base.git;

    base.git = (args) => {
      logged.push(args.join(" "));

      return git(args);
    };

    const p = prepareShip(base);
    expect(p.stack).toEqual(["feat/10-a", "feat/12-x", "feat/13-y"]);
    expect(p.stackBase).toBe("feat/10-a");
    expect(logged.find((l) => l.startsWith("log"))).toContain("feat/10-a..HEAD");
  });

  test("a one-layer stack and the bottom layer have no base", () => {
    expect(prepareShip(deps({ d: { stackOf: () => ["feat/12-x"] } })).stack).toBeNull();
    expect(prepareShip(deps({ d: { stackOf: () => ["feat/12-x", "feat/13-y"] } })).stackBase).toBeNull();
  });

  test("an open PR, dirty tree, unclaimed branch and no item", () => {
    const pr = { number: 5, url: "https://github.com/o/r/pull/5", isDraft: true, baseRefName: "main" };
    const p = prepareShip(deps({ git: { "status --porcelain": " M a.ts" }, gh: { "pr view": ok(JSON.stringify(pr)) }, d: { claimedBranch: () => "other", itemFromBranch: () => undefined } }));
    expect(p).toMatchObject({ pr, dirty: true, claimed: false, item: null });
  });

  test("a PR reply that is not JSON is no PR, and says so", () => {
    const p = prepareShip(deps({ gh: { "pr view": ok("nope") } }));
    expect(p.pr).toBeNull();
    expect(p.errors).toEqual(["gh pr view printed something that is not JSON"]);
  });

  test("a failed gh read is reported, not read as no PR or no permission", () => {
    const p = prepareShip(deps({ gh: { "pr view": bad("HTTP 401: bad credentials"), "repo view": bad("network down") } }));
    expect(p.pr).toBeNull();
    expect(p.own).toBe(false);
    expect(p.errors).toEqual([expect.stringContaining("gh repo view failed"), expect.stringContaining("HTTP 401")]);
  });
});
