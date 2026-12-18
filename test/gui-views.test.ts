import { describe, expect, test } from "bun:test";

import { isRustView, viewOf, type ViewReaders } from "../src/gui-views";
import { guiFixtures, GUI_SAMPLES as S } from "./helpers/gui-samples";

const readers: ViewReaders = {
  state: () => S.state,
  stats: () => ({ at: S.at, idleDays: S.idleDays, idle: S.idle, findings: S.findings }),
  review: () => S.reviewRows,
};

const fixtures = guiFixtures();

// the same inputs that built the frozen fixture, served through the route's function, give that fixture back
const SERVED: [string, string][] = [
  ["stats", "gui-stats.full"],
  ["review", "gui-review.full"],
];

describe("view replies", () => {
  test.each(SERVED)("%s is the %s fixture", (path, fixture) => {
    const reply = viewOf(path, readers);

    expect(reply.status).toBe(200);
    expect<unknown>(reply.body).toEqual(fixtures[fixture]);
  });

  const MISSING: [string, string][] = [
    ["nothing", "no view nothing"],
    ["stats/x", "no view stats/x"],
    ["review/ws1", "no view review/ws1"],
  ];

  test.each(MISSING)("%s is a 404", (path, error) => {
    expect(viewOf(path, readers)).toEqual({ status: 404, body: { error } });
  });

  test.each([["sidebar", true], ["agent/ws1", true], ["turns/ws1", true], ["requests", true], ["top/ws1", true], ["worklist", true], ["prs/prs", true], ["stats", false], ["review", false], ["nothing", false]])("%s is built by ob view: %p", (path, rust) => {
    expect(isRustView(path)).toBe(rust);
  });
});
