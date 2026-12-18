import { describe, expect, test } from "bun:test";

import { viewOf, type ViewReaders } from "../src/gui-views";
import { validate } from "./gui-schema";
import { guiFixtures, GUI_SAMPLES as S } from "./helpers/gui-samples";

const readers: ViewReaders = {
  state: () => S.state,
  agent: (ws) => ({ ws1: S.busy, ws2: S.waiting })[ws],
  turn: (ws) => (ws === "ws1" ? S.turnSummary : undefined),
  top: () => S.top,
  worklist: () => S.worklist,
  prList: (kind) => ({ at: kind === "prs" ? S.at : 0, rows: kind === "prs" ? S.prRows : [] }),
  stats: () => ({ at: S.at, idleDays: S.idleDays, idle: S.idle, findings: S.findings }),
  ring: () => S.ring,
  requests: () => S.requests,
  review: () => S.reviewRows,
};

const fixtures = guiFixtures();

// the same inputs that built the frozen fixture, served through the route's function, give that fixture back
const SERVED: [string, string][] = [
  ["sidebar", "gui-sidebar.full"],
  ["top/ws1", "gui-top.full"],
  ["worklist", "gui-worklist.full"],
  ["prs/prs", "gui-prs.full"],
  ["stats", "gui-stats.full"],
  ["turns/ws1", "gui-turns.full"],
  ["requests", "gui-requests.full"],
  ["review", "gui-review.full"],
];

describe("view replies", () => {
  test.each(SERVED)("%s is the %s fixture", (path, fixture) => {
    const reply = viewOf(path, readers);

    expect(reply.status).toBe(200);
    expect<unknown>(reply.body).toEqual(fixtures[fixture]);
  });

  test.each([["agent/ws2", "gui-agent"], ["prs/reviews", "gui-prs"], ["top/ws2", "gui-top"]])("%s validates against its schema", (path, schema) => {
    const reply = viewOf(path, readers);

    expect(reply.status).toBe(200);
    expect(validate(schema, reply.body)).toEqual([]);
  });

  const MISSING: [string, string][] = [
    ["nothing", "no view nothing"],
    ["top", "no view top"],
    ["top/ws9", "no workspace ws9"],
    ["agent/constructor", "no workspace constructor"],
    ["top/../x", "no view top/../x"],
    ["top/-x", "no view top/-x"],
    ["prs/other", "no view prs/other"],
    ["sidebar/ws1", "no view sidebar/ws1"],
    ["turns/ws1/more", "no view turns/ws1/more"],
  ];

  test.each(MISSING)("%s is a 404", (path, error) => {
    expect(viewOf(path, readers)).toEqual({ status: 404, body: { error } });
  });

  test("an agent with no record reads as empty", () => {
    const reply = viewOf("agent/ws1", { ...readers, agent: () => undefined });

    expect(reply.body).toMatchObject({ ws: "ws1", agent: { state: "empty" } });
  });
});
