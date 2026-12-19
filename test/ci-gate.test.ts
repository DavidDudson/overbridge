import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gateRow, gateRows, pendingChecks } from "../src/ci-gate";
import { gateOfSlug } from "../src/prlist-refresh";
import { hasRootCiGates, loadRootLayers } from "../src/config-read";
import type { PrRow } from "../src/pr-rows";

const row = (over: Partial<PrRow> = {}): PrRow => ({
  repo: "o/web",
  number: 1,
  title: "t",
  url: "https://github.com/o/web/pull/1",
  author: "a",
  draft: false,
  updatedAt: "2026-12-01T00:00:00Z",
  ci: "pending",
  pending: ["policy-bot: main", "UI Review"],
  ...over,
});

const GATE = /(?:policy-bot)|(?:UI Review)|(?:UI Tests)/i;

describe("pendingChecks", () => {
  test("names running check runs and pending or expected statuses, once each, sorted", () => {
    const names = pendingChecks([
      { name: "build", status: "IN_PROGRESS" },
      { name: "lint", status: "COMPLETED", conclusion: "SUCCESS" },
      { context: "policy-bot: main", state: "PENDING" },
      { context: "UI Review", state: "EXPECTED" },
      { context: "ok", state: "SUCCESS" },
      { name: "build", status: "QUEUED" },
    ]);

    expect(names).toEqual(["UI Review", "build", "policy-bot: main"]);
  });

  test("keeps a nameless running check as an empty name, so no gate can cover it", () => {
    expect(pendingChecks([{ status: "QUEUED" }])).toEqual([""]);
  });
});

describe("gateRow", () => {
  test("a PR waiting only on gates shows as passing", () => {
    expect(gateRow(row(), GATE)).toMatchObject({ ci: "success", gated: true });
  });

  test("a PR with a machine check still running stays pending", () => {
    const r = row({ pending: ["policy-bot: main", "build"] });

    expect(gateRow(r, GATE)).toBe(r);
  });

  test("no gates, a cut check list or an unknown pending list leaves the row as read", () => {
    const cut = row({ checksCut: true });
    const unknown = row({ pending: undefined });
    const plain = row();

    expect(gateRow(plain, undefined)).toBe(plain);
    expect(gateRow(cut, GATE)).toBe(cut);
    expect(gateRow(unknown, GATE)).toBe(unknown);
  });

  test.each<PrRow["ci"]>(["failure", "success"])("a %s PR is never changed", (ci) => {
    const settled = row({ ci });

    expect(gateRow(settled, GATE)).toBe(settled);
  });

  test("a gated row goes back to pending once the gate no longer covers it", () => {
    const gated = gateRow(row(), GATE);
    const back = gateRow(gated, /policy-bot/i);

    expect(back.ci).toBe("pending");
    expect(back.gated).toBeUndefined();
  });

  test("gating again with the same gate is stable", () => {
    expect(gateRow(gateRow(row(), GATE), GATE)).toMatchObject({ ci: "success", gated: true });
  });
});

/** Run `body` with a root whose config.yml is `yaml`. */
function withRoot<T>(yaml: string, body: () => T): T {
  const dir = mkdtempSync(join(tmpdir(), "overbridge-gates-"));
  const before = process.env.OVERBRIDGE_ROOT;

  process.env.OVERBRIDGE_ROOT = dir;
  writeFileSync(join(dir, "config.yml"), yaml);

  try {
    return body();
  } finally {
    if (before === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = before;
    rmSync(dir, { recursive: true, force: true });
  }
}

const GATES_YAML = `repos:
  web:
    ci:
      gates: ['policy-bot', 'UI (Review|Tests)']
owners:
  acme:
    ci:
      gates: ['approve']
`;

describe("gateOfSlug", () => {
  test("reads each repo's gates from the root layers, by GitHub slug", () => {
    withRoot(GATES_YAML, () => {
      const gateOf = gateOfSlug((slug) => (slug.toLowerCase() === "o/web" ? "web" : undefined));
      const rows = gateRows([row(), row({ repo: "o/other", number: 2 })], gateOf);

      expect(rows.map((r) => r.ci)).toEqual(["success", "pending"]);
    });
  });

  test("a repo layer replaces its owner's gates, which replace the defaults", () => {
    const yaml = "defaults: { ci: { gates: [base] } }\nowners: { o: { ci: { gates: [owner] } } }\nrepos: { web: { ci: { gates: [repo] } } }\n";

    withRoot(yaml, () => {
      const gateOf = gateOfSlug((slug) => (slug === "o/web" ? "web" : undefined));

      expect(["repo", "owner", "base"].map((name) => gateOf("o/web")?.test(name))).toEqual([true, false, false]);
      expect(["repo", "owner", "base"].map((name) => gateOf("o/other")?.test(name))).toEqual([false, true, false]);
      expect(["repo", "owner", "base"].map((name) => gateOf("x/y")?.test(name))).toEqual([false, false, true]);
    });
  });

  test("hasRootCiGates is false until some layer lists a gate", () => {
    withRoot("repos: { web: { ci: { gates: [] } } }\n", () => expect(hasRootCiGates(loadRootLayers())).toBe(false));
    withRoot(GATES_YAML, () => expect(hasRootCiGates(loadRootLayers())).toBe(true));
  });

  test("an unregistered repo still gets its owner's gates", () => {
    withRoot(GATES_YAML, () => {
      const gateOf = gateOfSlug(() => undefined);

      expect(gateOf("Acme/thing")?.test("approve-bot")).toBe(true);
      expect(gateOf("o/thing")).toBeUndefined();
    });
  });

  test("looks each slug up once", () => {
    withRoot(GATES_YAML, () => {
      const asked: string[] = [];

      const gateOf = gateOfSlug((slug) => {
        asked.push(slug);

        return "web";
      });

      const gates = [gateOf("o/web"), gateOf("O/Web")];

      expect(gates[0]).toBe(gates[1]);

      expect(asked).toEqual(["o/web"]);
    });
  });
});
