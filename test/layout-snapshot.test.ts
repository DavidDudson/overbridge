import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { layoutSpecs } from "../src/layout";
import { layoutScript } from "../src/tmux-layout";

// A fixed root keeps the snapshot independent of the machine it runs on.
const saved = process.env.OVERBRIDGE_ROOT;

beforeAll(() => void (process.env.OVERBRIDGE_ROOT = "/ws-root"));

afterAll(() => (saved === undefined ? delete process.env.OVERBRIDGE_ROOT : void (process.env.OVERBRIDGE_ROOT = saved)));

const script = (workspaces: string[], self: string[], opts = {}) => layoutScript("s", layoutSpecs(workspaces, self, opts));

describe("generated layout", () => {
  test("two workspaces, one resuming", () => {
    expect(script(["ws1", "ws2"], ["overbridge"], { resume: new Set(["ws2"]) })).toMatchSnapshot();
  });

  test("a wide sidebar and a self command with arguments", () => {
    expect(script(["ws1"], ["/usr/bin/bun", "/opt/overbridge/src/cli.ts"], { sidebarWidth: 40 })).toMatchSnapshot();
  });

  test("structure: the orchestration tab is sidebar | agent, every workspace tab sidebar | (top panel over agent)", () => {
    const specs = layoutSpecs(["a", "b", "c"], ["overbridge"]);
    const names = (t: (typeof specs)[number]) => [t.sidebar, ...(t.top ? [t.top] : []), t.main].map((p) => p.name);
    const [orchestration, work, prs, reviews, perf, checks, frozen, explore, ...tabs] = specs;
    expect(names(orchestration!)).toEqual(["sidebar", "@root · claude"]);
    expect(names(work!)).toEqual(["sidebar", "@work · worklist"]);
    expect(names(prs!)).toEqual(["sidebar", "@prs · prs"]);
    expect(names(reviews!)).toEqual(["sidebar", "@reviews · reviews"]);
    expect(names(perf!)).toEqual(["sidebar", "@perf · perf"]);
    expect(names(checks!)).toEqual(["sidebar", "@checks · checks"]);
    expect(names(frozen!)).toEqual(["sidebar", "@frozen · frozen"]);
    expect(names(explore!)).toEqual(["sidebar", "@explore · explore"]);
    expect(tabs).toHaveLength(3);

    for (const tab of tabs) {
      expect(names(tab).map((n) => n.replace(/^\w+ · /, ""))).toEqual(["sidebar", "top", "claude"]);
    }
  });
});
