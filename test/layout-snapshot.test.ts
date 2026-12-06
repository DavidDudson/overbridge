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
const WORKSPACE_TAB = 11;
const FIRST_WORKSPACE = ROOT_TAB + LIST_TABS * LIST_TAB;

describe("generated layout", () => {
  let lines: string[] = [];
  beforeAll(() => void (lines = script(["ws1", "ws2"], ["overbridge"], { resume: new Set(["ws2"]) })));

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

  test("a list tab: one pane and the sidebar", () => {
    expect(lines.slice(ROOT_TAB, ROOT_TAB + LIST_TAB)).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "@work" "-c" "/ws-root" "overbridge worklist"',
      '"select-pane" "-t" "s:1" "-T" "@work · worklist"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:1" "-c" "/ws-root" "overbridge sidebar --ws @work"',
      '"select-pane" "-t" "s:1" "-T" "sidebar"',
    ]);
  });

  test("the list tabs open in order, each with its own pane command", () => {
    const opened = lines.slice(ROOT_TAB, FIRST_WORKSPACE).filter((l) => l.startsWith('"new-window"'));
    expect(opened).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "@work" "-c" "/ws-root" "overbridge worklist"',
      '"new-window" "-d" "-t" "s:" "-n" "@prs" "-c" "/ws-root" "overbridge prs"',
      '"new-window" "-d" "-t" "s:" "-n" "@reviews" "-c" "/ws-root" "overbridge reviews"',
      '"new-window" "-d" "-t" "s:" "-n" "@requests" "-c" "/ws-root" "overbridge requests"',
      '"new-window" "-d" "-t" "s:" "-n" "@perf" "-c" "/ws-root" "overbridge perf"',
      '"new-window" "-d" "-t" "s:" "-n" "@explore" "-c" "/ws-root" "overbridge explore"',
    ]);
  });

  test("a workspace tab: agent, diff column, top panel over the agent, sidebar", () => {
    expect(lines.slice(FIRST_WORKSPACE, FIRST_WORKSPACE + WORKSPACE_TAB)).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "ws1" "-c" "/ws-root/ws1" "overbridge claude ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · claude"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"split-window" "-h" "-l" "50%" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge diff-pane --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · diff"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"select-pane" "-t" "s:7" "-L"',
      '"split-window" "-f" "-b" "-v" "-l" "5" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge top --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "top"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:7" "-c" "/ws-root/ws1" "overbridge sidebar --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "sidebar"',
    ]);
  });

  test("a resuming workspace restarts its agent with --continue and nothing else differs", () => {
    const first = lines.slice(FIRST_WORKSPACE, FIRST_WORKSPACE + WORKSPACE_TAB);
    const second = lines.slice(FIRST_WORKSPACE + WORKSPACE_TAB, FIRST_WORKSPACE + 2 * WORKSPACE_TAB);
    expect(second[0]).toBe('"new-window" "-d" "-t" "s:" "-n" "ws2" "-c" "/ws-root/ws2" "overbridge claude ws2 -- --continue"');
    expect(second.slice(1)).toEqual(first.slice(1).map((l) => l.replaceAll("ws1", "ws2").replaceAll("s:7", "s:8")));
  });

  test("a wide sidebar and a self command with arguments", () => {
    const wide = script(["ws1"], ["/usr/bin/bun", "/opt/overbridge/src/cli.ts"], { sidebarWidth: 40 });
    expect(wide[0]).toBe('"new-session" "-d" "-s" "s" "-n" "@root" "-c" "/ws-root" "/usr/bin/bun /opt/overbridge/src/cli.ts claude @root"');
    expect(wide[3]).toBe('"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:0" "-c" "/ws-root" "/usr/bin/bun /opt/overbridge/src/cli.ts sidebar --ws @root"');
    expect(wide.slice(FIRST_WORKSPACE, FIRST_WORKSPACE + WORKSPACE_TAB)).toEqual([
      '"new-window" "-d" "-t" "s:" "-n" "ws1" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts claude ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · claude"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"split-window" "-h" "-l" "50%" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts diff-pane --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "ws1 · diff"',
      '"set-option" "-p" "-t" "s:7" "pane-border-status" "top"',
      '"select-pane" "-t" "s:7" "-L"',
      '"split-window" "-f" "-b" "-v" "-l" "5" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts top --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "top"',
      '"split-window" "-f" "-b" "-h" "-l" "25%" "-t" "s:7" "-c" "/ws-root/ws1" "/usr/bin/bun /opt/overbridge/src/cli.ts sidebar --ws ws1"',
      '"select-pane" "-t" "s:7" "-T" "sidebar"',
    ]);
  });

  test("structure: the orchestration tab is sidebar | agent, every workspace tab sidebar | (top panel over agent)", () => {
    const specs = layoutSpecs(["a", "b", "c"], ["overbridge"]);
    const names = (t: (typeof specs)[number]) => [t.sidebar, ...(t.top ? [t.top] : []), t.main].map((p) => p.name);
    const [orchestration, work, prs, reviews, requests, perf, explore, ...tabs] = specs;
    expect(names(orchestration!)).toEqual(["sidebar", "@root · claude"]);
    expect(names(work!)).toEqual(["sidebar", "@work · worklist"]);
    expect(names(prs!)).toEqual(["sidebar", "@prs · prs"]);
    expect(names(reviews!)).toEqual(["sidebar", "@reviews · reviews"]);
    expect(names(requests!)).toEqual(["sidebar", "@requests · requests"]);
    expect(names(perf!)).toEqual(["sidebar", "@perf · perf"]);
    expect(names(explore!)).toEqual(["sidebar", "@explore · explore"]);
    expect(tabs).toHaveLength(3);

    for (const tab of tabs) {
      expect(names(tab).map((n) => n.replace(/^\w+ · /, ""))).toEqual(["sidebar", "top", "claude"]);
    }
  });
});
