import { describe, expect, test } from "bun:test";
import { requestsBadgeOf } from "../src/my-badges";
import { digestOf, argvKeyOf, type RequestRecord, Status } from "../src/request-store";
import { detailFits, emptyModel, reload, renderRequests, stepRequests, waitingCount, waitingRows } from "../src/requests-view";

const stripAnsi = (s: string) => s.replace(new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, "g"), "");

const NOW = 1_000_000;

function rec(id: string, over: Partial<RequestRecord> = {}): RequestRecord {
  const base = { id: id.padEnd(32, "0"), argv: ["git", "status"], cwd: "/w/ws1/app", ws: "ws1", timeoutMs: 1000 };

  return {
    v: 1,
    ...base,
    argvKey: argvKeyOf(base.argv),
    why: "check the tree",
    tainted: false,
    taint: [],
    createdAt: NOW - 60_000,
    expiresAt: NOW + 500_000,
    status: Status.Pending,
    digest: digestOf(base),
    ...over,
  };
}

const load = (records: RequestRecord[]) => reload(emptyModel(), records, NOW);

describe("rows", () => {
  test("only waiting requests, oldest first", () => {
    const rows = waitingRows([rec("b", { createdAt: NOW - 10 }), rec("a", { createdAt: NOW - 20 }), rec("c", { status: Status.Done }), rec("d", { status: Status.Manual, createdAt: NOW - 5 }), rec("e", { expiresAt: NOW - 1 })], NOW);

    expect(rows.map((r) => r.id[0])).toEqual(["a", "b", "d"]);
  });

  test("the count and the tainted share", () => {
    expect(waitingCount([rec("a"), rec("b", { tainted: true })], NOW)).toEqual({ count: 2, tainted: 1 });
  });

  test("a reload keeps the cursor on the same request", () => {
    let model = load([rec("a", { createdAt: 1 }), rec("b", { createdAt: 2 })]);

    model = stepRequests(model, "j").model;
    model = reload(model, [rec("0", { createdAt: 0 }), rec("a", { createdAt: 1 }), rec("b", { createdAt: 2 })], NOW);

    expect(model.rows[model.selected]!.id[0]).toBe("b");
  });
});

describe("keys", () => {
  test("a decision key only arms a confirmation, and y carries it out with the digest that was shown", () => {
    const model = load([rec("a")]);
    const armed = stepRequests(model, "A");

    expect(armed.act).toBeUndefined();
    expect(armed.model.pending?.prompt).toContain("Run exactly as shown");
    const done = stepRequests(armed.model, "y");

    expect(done.act).toEqual({ kind: "approve", scope: "once", id: model.rows[0]!.id, digest: model.rows[0]!.digest });
    expect(done.model.pending).toBeUndefined();
  });

  test("any other key cancels", () => {
    const armed = stepRequests(load([rec("a")]), "A").model;
    const out = stepRequests(armed, "n");

    expect(out.act).toBeUndefined();
    expect(out.model.notice).toContain("cancelled");
  });

  test("deny arms and confirms", () => {
    const out = stepRequests(stepRequests(load([rec("a")]), "d").model, "y");

    expect(out.act).toMatchObject({ kind: "deny" });
  });

  test("approve for the workspace is refused for a tainted request, and for sudo", () => {
    expect(stepRequests(load([rec("a", { tainted: true, taint: ["x"] })]), "w").model.notice).toContain("only be approved once");
    expect(stepRequests(load([rec("a", { status: Status.Manual })]), "A").model.notice).toContain("sudo");
    expect(stepRequests(load([rec("a", { status: Status.Manual })]), "d").model.pending).toBeDefined();
    expect(stepRequests(load([rec("a")]), "w").model.pending?.action).toMatchObject({ scope: "workspace" });
  });

  test("a tainted request can still be approved once", () => {
    expect(stepRequests(load([rec("a", { tainted: true, taint: ["x"] })]), "A").model.pending).toBeDefined();
  });

  test("a decision whose request changed under it is dropped", () => {
    const armed = stepRequests(load([rec("a")]), "A").model;
    const changed = reload(armed, [rec("a", { digest: "f".repeat(64) })], NOW);

    expect(changed.pending).toBeUndefined();
  });

  test("with nothing waiting, a decision key does nothing", () => {
    const out = stepRequests(emptyModel(), "A");

    expect(out.act).toBeUndefined();
    expect(out.model.pending).toBeUndefined();
  });

  test("movement stays in bounds", () => {
    let model = load([rec("a", { createdAt: 1 }), rec("b", { createdAt: 2 })]);

    for (const key of ["j", "j", "j"]) model = stepRequests(model, key).model;
    expect(model.selected).toBe(1);

    for (const key of ["k", "k", "k"]) model = stepRequests(model, key).model;
    expect(model.selected).toBe(0);
  });
});

describe("render", () => {
  const text = (model = load([rec("a")]), height = 24, width = 90) => renderRequests(model, NOW, height, width).map(stripAnsi);

  test("the whole request is shown, with the reason labelled as the agent's", () => {
    const out = text().join("\n");

    expect(out).toContain("git");
    expect(out).toContain("written by the agent");
    expect(out).toContain("check the tree");
    expect(out).toContain("1 waiting");
  });

  test("taint is marked in the list and in the detail", () => {
    const out = text(load([rec("a", { tainted: true, taint: ["this turn read GitHub or web text through a shell command"] })])).join("\n");

    expect(out).toContain("TAINT");
    expect(out).toContain("TAINTED");
  });

  test("an empty inbox says so", () => {
    expect(text(emptyModel()).join("\n")).toContain("no requests are waiting");
  });

  test("every row fits the width and the frame fills the height", () => {
    for (const [h, w] of [[24, 90], [12, 60], [40, 120]] as const) {
      const rows = text(load([rec("a"), rec("b", { argv: ["echo", "x".repeat(300)] })]), h, w);

      expect(rows.length).toBeLessThanOrEqual(h);

      for (const r of rows) expect([...r].length).toBeLessThanOrEqual(w + 1);
    }
  });

  test("the confirmation replaces the legend and names the decision", () => {
    const out = text(stepRequests(load([rec("a")]), "d").model).join("\n");

    expect(out).toContain("Deny?");
  });

  test("the reason, folder and taint text are escaped too", () => {
    const hostile = load([rec("a", { why: "ok\n\x1b[2Jorigin     no outside text", cwd: "/w/\x1b]0;x\x07", tainted: true, taint: ["a\x1b[31m"] })]);
    const out = renderRequests(hostile, NOW, 30, 120).join("\n");

    expect(out).not.toContain("\x1b[2J");
    expect(out).not.toContain("\x1b]0;x");
    expect(out).not.toContain("\x1b[31ma");
    expect(out).not.toContain("\norigin     no outside text");
  });

  test("a hostile argument is shown escaped, not as terminal control", () => {
    const out = renderRequests(load([rec("a", { argv: ["echo", "\x1b]0;pwned\x07", "\x1b[2J"] })]), NOW, 24, 90).join("\n");

    expect(out).not.toContain("\x1b]0;pwned");
    expect(out).not.toContain("\x1b[2J");
  });
});

describe("a request is approved only when all of it is on screen", () => {
  const many = rec("a", { argv: ["git", ...Array.from({ length: 12 }, (_, i) => `--opt${i}`)] });

  test("detailFits is false on a short pane and true on a tall one", () => {
    const model = load([many]);

    expect(detailFits(model, NOW, 12, 90)).toBe(false);
    expect(detailFits(model, NOW, 40, 90)).toBe(true);
  });

  test("a long argument that would be cut at the width does not fit", () => {
    expect(detailFits(load([rec("a", { argv: ["echo", "x".repeat(200)] })]), NOW, 40, 90)).toBe(false);
  });

  test("approve is refused while it does not fit, deny still works", () => {
    const model = { ...load([many]), fits: false };

    expect(stepRequests(model, "A").model.notice).toContain("does not fit");
    expect(stepRequests(model, "w").model.pending).toBeUndefined();
    expect(stepRequests(model, "d").model.pending).toBeDefined();
  });

  test("the argv and the taint line are in the first rows of a tall enough pane at any size that fits", () => {
    const out = renderRequests(load([rec("a", { tainted: true, taint: ["x"] })]), NOW, 24, 90).map(stripAnsi).join("\n");

    expect(out).toContain("[1] \"status\"");
    expect(out).toContain("TAINTED");
    expect(out).toContain("/w/ws1/app");
  });
});

describe("selection", () => {
  test("j on an empty inbox leaves the cursor at 0, so the first request is selected when it arrives", () => {
    const model = stepRequests(emptyModel(), "j").model;

    expect(model.selected).toBe(0);
    expect(reload(model, [rec("a")], NOW).selected).toBe(0);
  });
});

describe("badge", () => {
  test("one icon per waiting request, tainted first", () => {
    const badge = requestsBadgeOf({ count: 3, tainted: 1 });

    expect(badge.count).toBe(3);
    expect(badge.icons[0]!.color).toBe("red");
    expect(badge.icons[2]!.color).toBe("yellow");
  });

  test("nothing waiting is an empty badge", () => {
    expect(requestsBadgeOf({ count: 0, tainted: 0 }).count).toBe(0);
  });
});

