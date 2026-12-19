import { describe, expect, test } from "bun:test";
import { showTerminal, singleFlight, toggleTerminal, type TerminalDeps } from "../src/explore";
import { type Mux, type MuxPane, type NewPane, tmuxMux } from "../src/mux";
import { buttons, type TopSnapshot } from "../src/top";
import { ORCHESTRATION_TABS } from "../src/orchestration";

const terminalTitle = (repo: string) => `@explore · terminal · ${repo}`;

describe("singleFlight", () => {
  test("joins a call in flight for the same key, and starts again once it settles", async () => {
    const calls: string[] = [];
    let finish = (_: string) => {};

    const run = singleFlight((key: string) => {
      calls.push(key);

      return new Promise<string>((resolve) => {
        finish = resolve;
      });
    });

    const first = run("web");
    const joined = run("web");
    expect(calls).toEqual(["web"]);
    finish("done");
    expect(await first).toBe("done");
    expect(await joined).toBe("done");

    void run("web");
    expect(calls).toEqual(["web", "web"]);
  });

  test("keeps keys apart", () => {
    const calls: string[] = [];

    const run = singleFlight((key: string) => {
      calls.push(key);

      return new Promise<string>(() => {});
    });

    void run("web");
    void run("api");
    expect(calls).toEqual(["web", "api"]);
  });
});

function fakeMux(panes: MuxPane[], overrides: Partial<Mux> = {}) {
  const opened: NewPane[] = [];
  const closed: string[] = [];

  const mux: Mux = {
    ...tmuxMux(() => ({ ok: false, stdout: "" })),
    ownPaneId: () => "self",
    listPanes: () => panes,
    newPane: (req: NewPane) => {
      opened.push(req);

      return true;
    },
    closePane: (id: string) => {
      closed.push(id);

      return true;
    },
    ...overrides,
  };

  const deps: TerminalDeps = { mux, self: ["overbridge"] };

  return { deps, opened, closed };
}

const pane = (id: string, title: string): MuxPane => ({ id, title, tab: "@explore", exited: false });

describe("explore terminal", () => {
  test("showTerminal opens one below the panel, in the repo's shell", () => {
    const { deps, opened } = fakeMux([]);

    expect(showTerminal("web", deps)).toBeUndefined();
    expect(opened).toHaveLength(1);
    expect(opened[0]).toMatchObject({ anchor: "self", direction: "down", title: terminalTitle("web"), command: ["overbridge", "explore", "shell", "web"] });
  });

  test("showTerminal swaps another repo's terminal for this one's and keeps an open one", () => {
    const swap = fakeMux([pane("1", terminalTitle("api"))]);
    showTerminal("web", swap.deps);
    expect(swap.closed).toEqual(["1"]);
    expect(swap.opened).toHaveLength(1);

    const keep = fakeMux([pane("2", terminalTitle("web"))]);
    showTerminal("web", keep.deps);
    expect(keep.closed).toEqual([]);
    expect(keep.opened).toEqual([]);
  });

  test("toggleTerminal closes an open one and opens a missing one", () => {
    const open = fakeMux([pane("2", terminalTitle("web"))]);
    toggleTerminal("web", open.deps);
    expect(open.closed).toEqual(["2"]);

    const missing = fakeMux([]);
    toggleTerminal("web", missing.deps);
    expect(missing.opened).toHaveLength(1);
  });
});

describe("explore panel", () => {
  test("@explore is the last orchestration tab and runs the explore pane", () => {
    expect(ORCHESTRATION_TABS.at(-1)).toMatchObject({ tab: "@explore", pane: "explore" });
  });

  test("offers only the panes it is given, and no back button, since the list stays beside it", () => {
    const snap: TopSnapshot = { ws: "@explore", dir: "/x", links: [], apps: [], editor: "zed", panes: ["terminal"] };

    expect(buttons(snap).map((b) => b.key)).toEqual(["e", "t"]);
  });
});
