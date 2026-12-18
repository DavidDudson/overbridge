import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { layoutSpecs } from "../src/layout";
import { layoutScript } from "../src/tmux-layout";

// A fixed root keeps the expected text independent of the machine it runs on.
const saved = process.env.OVERBRIDGE_ROOT;

beforeAll(() => void (process.env.OVERBRIDGE_ROOT = "/ws-root"));

afterAll(() => (saved === undefined ? delete process.env.OVERBRIDGE_ROOT : void (process.env.OVERBRIDGE_ROOT = saved)));

const script = (workspaces: string[], self: string[], opts = {}) => layoutScript("s", layoutSpecs(workspaces, self, opts)).split("\n");

// Line counts of each block of the script: the root tab, each of the six list tabs, each workspace tab.
const ROOT_TAB = 5;
const LIST_TAB = 4;
const LIST_TABS = 6;
const WORKSPACE_TAB = 15;
const FIRST_WORKSPACE = ROOT_TAB + LIST_TABS * LIST_TAB;
const LIST_NAMES = ["@work", "@prs", "@requests", "@local-review", "@perf", "@explore"];

let lines: string[] = [];

beforeAll(() => void (lines = script(["ws1", "ws2"], ["overbridge"], { resume: new Set(["ws2"]) })));

describe("generated layout", () => {
  test("the script is the root tab, six list tabs, one block per workspace, the focus line and a trailing newline", () => {
    expect(lines).toHaveLength(FIRST_WORKSPACE + 2 * WORKSPACE_TAB + 2);
    expect(lines.at(-2)).toBe('"select-window" "-t" "s:0"');
    expect(lines.at(-1)).toBe("");
  });

  test("the orchestration tab: its agent, then the sidebar split to its left", () => {
    expect(lines.slice(0, ROOT_TAB)).toEqual([
      '"new-session" "-d" "-s" "s" "-n" "@root" "-c" "/ws-root" "overbridge claude @root"',
      '"select-pane" "-t" "s:0" "-T" "@root · claude"',
      '"set-option" "-p" "-t" "s:0" "pane-border-status" "top"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:0" "-c" "/ws-root" "overbridge sidebar --ws @root"',
      '"select-pane" "-t" "s:0" "-T" "sidebar"',
    ]);
  });

  test.each([
    ["@work","worklist"],
    ["@prs","prs"],
    ["@requests","requests"],
    ["@local-review","local-review-pane"],
    ["@perf","perf"],
    ["@explore","explore"],
  ])("list tab %s: its pane and the sidebar", (name, command) => {
    const i = LIST_NAMES.indexOf(name);
    expect(lines.slice(ROOT_TAB + i * LIST_TAB, ROOT_TAB + (i + 1) * LIST_TAB)).toEqual([
      `"new-window" "-d" "-t" "s:" "-n" "${name}" "-c" "/ws-root" "overbridge ${command}"`,
      `"select-pane" "-t" "s:${i + 1}" "-T" "${name} · ${command}"`,
      `"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:${i + 1}" "-c" "/ws-root" "overbridge sidebar --ws ${name}"`,
      `"select-pane" "-t" "s:${i + 1}" "-T" "sidebar"`,
    ]);
  });

  test("a workspace tab: agent, diff column, top panel over the agent, sidebar", () => {
    expect(lines.slice(FIRST_WORKSPACE, FIRST_WORKSPACE + WORKSPACE_TAB)).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "ws1" "-c" "/ws-root/ws1" "overbridge claude ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · claude"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"split-window" "-h" "-l" "50%" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge diff pane --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · diff"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"select-pane" "-t" "s:7" "-L"',
      '"split-window" "-b" "-v" "-l" "6" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge turns --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · turns"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"select-pane" "-t" "s:7" "-D"',
      '"split-window" "-f" "-b" "-v" "-l" "3" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge top --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "top"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge sidebar --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "sidebar"',
    ]);
  });

});

describe("generated layout, resume, self command and structure", () => {
  test("a resuming workspace restarts its agent with --continue", () => {
    expect(lines.slice(FIRST_WORKSPACE + WORKSPACE_TAB, FIRST_WORKSPACE + 2 * WORKSPACE_TAB)).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "ws2" "-c" "/ws-root/ws2" "overbridge claude ws2 -- --continue"',
      '"select-pane" "-t" "s:8" "-T" "ws2 · claude"',
      '"set-option" "-p" "-t" "s:8" "pane-border-status" "top"',
      '"split-window" "-h" "-l" "50%" "-t" "s:8" "-c" "/ws-root/ws2" "overbridge diff pane --ws ws2"',
      '"select-pane" "-t" "s:8" "-T" "ws2 · diff"',
      '"set-option" "-p" "-t" "s:8" "pane-border-status" "top"',
      '"select-pane" "-t" "s:8" "-L"',
      '"split-window" "-b" "-v" "-l" "6" "-t" "s:8" "-c" "/ws-root/ws2" "overbridge turns --ws ws2"',
      '"select-pane" "-t" "s:8" "-T" "ws2 · turns"',
      '"set-option" "-p" "-t" "s:8" "pane-border-status" "top"',
      '"select-pane" "-t" "s:8" "-D"',
      '"split-window" "-f" "-b" "-v" "-l" "3" "-t" "s:8" "-c" "/ws-root/ws2" "overbridge top --ws ws2"',
      '"select-pane" "-t" "s:8" "-T" "top"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:8" "-c" "/ws-root/ws2" "overbridge sidebar --ws ws2"',
      '"select-pane" "-t" "s:8" "-T" "sidebar"',
    ]);
  });

  test("a self command with arguments is split into the pane command, not the tmux argv", () => {
    const wide = script(["ws1"], ["/usr/bin/bun", "/opt/overbridge/src/cli.ts"], {});
    expect(wide[0]).toBe('"new-session" "-d" "-s" "s" "-n" "@root" "-c" "/ws-root" "/usr/bin/bun /opt/overbridge/src/cli.ts claude @root"');
    expect(wide.slice(0, ROOT_TAB)[3]).toBe('"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:0" "-c" "/ws-root" "/usr/bin/bun /opt/overbridge/src/cli.ts sidebar --ws @root"');
    expect(wide.slice(FIRST_WORKSPACE, FIRST_WORKSPACE + WORKSPACE_TAB)).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "ws1" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts claude ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · claude"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"split-window" "-h" "-l" "50%" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts diff pane --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · diff"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"select-pane" "-t" "s:7" "-L"',
      '"split-window" "-b" "-v" "-l" "6" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts turns --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · turns"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"select-pane" "-t" "s:7" "-D"',
      '"split-window" "-f" "-b" "-v" "-l" "3" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts top --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "top"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts sidebar --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "sidebar"',
    ]);
  });

  test("structure: the orchestration tab is sidebar | agent, every workspace tab sidebar | (top panel over agent)", () => {
    const specs = layoutSpecs(["a", "b", "c"], ["overbridge"]);
    const names = (t: (typeof specs)[number]) => [t.sidebar, ...(t.top ? [t.top] : []), t.main].map((p) => p.name);
    const [orchestration, work, prs, requests, localReview, perf, explore, ...tabs] = specs;
    expect(names(orchestration!)).toEqual(["sidebar", "@root · claude"]);
    expect(names(work!)).toEqual(["sidebar", "@work · worklist"]);
    expect(names(prs!)).toEqual(["sidebar", "@prs · prs"]);
    expect(names(requests!)).toEqual(["sidebar", "@requests · requests"]);
    expect(names(localReview!)).toEqual(["sidebar", "@local-review · local-review-pane"]);
    expect(names(perf!)).toEqual(["sidebar", "@perf · perf"]);
    expect(names(explore!)).toEqual(["sidebar", "@explore · explore"]);
    expect(tabs).toHaveLength(3);

    for (const tab of tabs) {
      expect(names(tab).map((n) => n.replace(/^\w+ · /, ""))).toEqual(["sidebar", "top", "claude"]);
    }
  });
});
