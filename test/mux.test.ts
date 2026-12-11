import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { layoutSpecs, workspaceTabSpec } from "../src/layout";
import { defaultMux, fitPause, metered, type MuxExec, TabFocus, tmuxMux } from "../src/mux";
import { SIDEBAR_PERCENT } from "../src/pane-widths";
import { layoutScript, tmuxConf, tmuxQuote } from "../src/tmux-layout";

const self = ["ob"];
const ok = (stdout = ""): ReturnType<MuxExec> => ({ ok: true, stdout });

/** An exec that records its calls and answers from `answer` (first match by the joined argv prefix). */
const recorder = (answer: (cmd: string[]) => ReturnType<MuxExec> = () => ok()) => {
  const calls: string[][] = [];
  const exec: MuxExec = (cmd) => (calls.push(cmd), answer(cmd));

  return { calls, exec };
};

describe("defaultMux", () => {
  test("is tmux, reaching the session by name from outside it", () => {
    const r = recorder();
    defaultMux({}, r.exec).tabs();
    expect(r.calls[0]!.slice(0, 2)).toEqual(["tmux", "list-windows"]);
    expect(defaultMux({ TMUX: "x" }, r.exec).inSession()).toBe(true);
    expect(defaultMux({}, r.exec).inSession()).toBe(false);
  });
});

describe("tmuxMux view", () => {
  test("tabs and the focused tab come from one list-windows call", () => {
    const calls: string[][] = [];

    const mux = tmuxMux(
      (cmd) => {
        calls.push(cmd);

        return { ok: true, stdout: "@0|||a|||0\n@1|||@root|||1\n" };
      },
      { session: "s", env: {} },
    );

    expect(mux.view()).toEqual({ tabs: ["a", "@root"], focused: "@root" });
    expect(calls).toHaveLength(1);
    expect(calls[0]).toContain("list-windows");
  });

  test("a failed call reads as no tabs and no focus", () => {
    const mux = tmuxMux(() => ({ ok: false, stdout: "" }), { session: "s", env: {} });
    expect(mux.view()).toEqual({ tabs: [] });
  });

  test("no active window leaves focus unknown", () => {
    const mux = tmuxMux(() => ({ ok: true, stdout: "@0|||a|||0\n" }), { session: "s", env: {} });
    expect(mux.view()).toEqual({ tabs: ["a"] });
  });
});

describe("metered exec", () => {
  test("records the subcommand and time of every spawn, never the arguments", () => {
    const seen: string[] = [];
    const file = `${process.env.TMPDIR ?? "/tmp"}/overbridge-metered-${process.pid}.jsonl`;
    const exec = metered(() => ({ ok: true, stdout: "" }), { OVERBRIDGE_RENDER_STATS: file });
    exec(["tmux", "list-windows", "-t", "=secret-session"]);
    seen.push(readFileSync(file, "utf8"));
    rmSync(file, { force: true });
    expect(seen[0]).toContain('"sub":"list-windows"');
    expect(seen[0]).not.toContain("secret-session");
  });
});

describe("defaultMux metering", () => {
  test("records spawns only when render stats are on", () => {
    const file = `${process.env.TMPDIR ?? "/tmp"}/overbridge-metered-default-${process.pid}.jsonl`;

    try {
      defaultMux({ TMUX: "1" }, () => ({ ok: true, stdout: "" })).tabs();
      expect(readFileSync(file, "utf8")).toBe("");
    } catch {
      // no file is the point
    }

    defaultMux({ TMUX: "1", OVERBRIDGE_RENDER_STATS: file }, () => ({ ok: true, stdout: "" })).tabs();
    expect(readFileSync(file, "utf8")).toContain('"sub":"list-windows"');
    rmSync(file, { force: true });
  });

  test("a start-server call is named for its subcommand, not the leading -f", () => {
    const file = `${process.env.TMPDIR ?? "/tmp"}/overbridge-metered-f-${process.pid}.jsonl`;
    metered(() => ({ ok: true, stdout: "" }), { OVERBRIDGE_RENDER_STATS: file })(["tmux", "-f", "conf", "start-server"]);
    expect(readFileSync(file, "utf8")).toContain('"sub":"start-server"');
    rmSync(file, { force: true });
  });
});

describe("tmuxMux argv", () => {
  const windows = "@0|||@root\n@1|||w1\n@2|||w2\n";

  const mux = (answer?: (cmd: string[]) => ReturnType<MuxExec>) => {
    const r = recorder(answer);

    return { ...r, mux: tmuxMux(r.exec, { session: "s", env: {} }) };
  };

  test("targets windows by id, because a name starting with @ is read as an id even after =", () => {
    const t = mux((cmd) => (cmd[1] === "list-windows" ? ok(windows) : ok()));
    expect(t.mux.goToTab("@root").ok).toBe(true);
    expect(t.calls.at(-1)).toEqual(["tmux", "select-window", "-t", "@0"]);
    expect(t.mux.goToTab("missing").ok).toBe(false);
    expect(t.mux.closeTab("w2")).toBe(true);
    expect(t.calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@2"]);
  });

  test("goes to a tab and focuses its pane in one tmux call, so the screen repaints once", () => {
    const t = mux((cmd) => (cmd[1] === "list-windows" ? ok(windows) : ok()));
    expect(t.mux.goToTab("w1", "%7").ok).toBe(true);
    expect(t.calls.at(-1)).toEqual(["tmux", "select-window", "-t", "@1", ";", "select-pane", "-t", "%7"]);
  });

  test("a stale pane id still leaves you on the tab", () => {
    const t = mux((cmd) => (cmd[1] === "list-windows" ? ok(windows) : cmd.includes("select-pane") ? { ok: false, stdout: "", stderr: "can't find pane" } : ok()));
    expect(t.mux.goToTab("w1", "%9").ok).toBe(true);
    expect(t.calls.at(-1)).toEqual(["tmux", "select-window", "-t", "@1"]);
  });

  test("reads tabs and panes from -F formats, not from text output", () => {
    const t = mux((cmd) => (cmd[1] === "list-windows" ? ok(windows) : ok("%1|||w1|||w1 · claude|||0\n%2|||w1|||w1 · terminal|||1\n")));
    expect(t.mux.tabs()).toEqual(["@root", "w1", "w2"]);
    expect(t.calls[0]).toEqual(["tmux", "list-windows", "-t", "=s", "-F", "#{window_id}|||#{window_name}|||#{window_active}"]);
    expect(t.mux.listPanes()).toEqual([
      { id: "%1", tab: "w1", title: "w1 · claude", exited: false },
      { id: "%2", tab: "w1", title: "w1 · terminal", exited: true },
    ]);
  });

  test("moves a tab to its slot by swapping it left past each neighbour", () => {
    const t = mux((cmd) => (cmd[1] === "list-windows" ? ok("@0|||w1\n@1|||w2\n@2|||@root\n") : ok()));
    t.mux.moveTab("@root", 0);
    expect(t.calls.filter((c) => c[1] === "swap-window")).toEqual([
      ["tmux", "swap-window", "-d", "-s", "@2", "-t", "@1", ";", "swap-window", "-d", "-s", "@2", "-t", "@0"],
    ]);
  });

  test("a failed swap batch is finished from the live order, not replayed", () => {
    let listed = 0;
    const t = mux((cmd) => (cmd[1] === "list-windows" ? ok(++listed <= 2 ? "@0|||w1\n@1|||w2\n@2|||@root\n" : "@0|||w1\n@2|||@root\n") : cmd.includes(";") ? { ok: false, stdout: "", stderr: "no window" } : ok()));
    t.mux.moveTab("@root", 0);
    expect(t.calls.filter((c) => c[1] === "swap-window").at(-1)).toEqual(["tmux", "swap-window", "-d", "-s", "@2", "-t", "@0"]);
    expect(t.calls.filter((c) => c[1] === "swap-window")).toHaveLength(2);
  });

  test("a floating pane is a tmux popup that closes with its command, not a split", () => {
    const t = mux(() => ok());
    expect(t.mux.newPane({ anchor: "%3", direction: "right", title: "w · diff", cwd: "/d", command: ["ob", "diff", "a b"], closeOnExit: true, floating: true })).toBe(true);
    expect(t.calls).toEqual([["tmux", "display-popup", "-E", "-w", "90%", "-h", "90%", "-T", "w · diff", "-d", "/d", "ob diff 'a b'"]]);
  });

  test("a new pane is split from its anchor, then titled by the id tmux printed", () => {
    const t = mux((cmd) => (cmd[1] === "split-window" ? ok("%9\n") : ok()));
    expect(t.mux.newPane({ anchor: "%3", direction: "right", title: "w · terminal", cwd: "/d", command: ["ob", "shell", "a b"], closeOnExit: false })).toBe(true);
    expect(t.calls).toEqual([
      ["tmux", "split-window", "-P", "-F", "#{pane_id}", "-t", "%3", "-h", "-c", "/d", "ob shell 'a b'"],
      ["tmux", "select-pane", "-t", "%9", "-T", "w · terminal"],
    ]);
  });

  test("a new pane with a size takes that share of the split", () => {
    const t = mux((cmd) => (cmd[1] === "split-window" ? ok("%9\n") : ok()));
    t.mux.newPane({ anchor: "%3", direction: "right", size: "75%", title: "w · panel", cwd: "/d", command: ["ob", "panel"], closeOnExit: true });
    expect(t.calls[0]).toEqual(["tmux", "split-window", "-P", "-F", "#{pane_id}", "-t", "%3", "-h", "-l", "75%", "-c", "/d", "ob panel"]);
  });

  test("focusing a pane selects its window first", () => {
    const t = mux();
    expect(t.mux.focusPane("%4")).toBe(true);
    expect(t.calls).toEqual([["tmux", "select-window", "-t", "%4"], ["tmux", "select-pane", "-t", "%4"]]);
  });

  test("opening a tab runs the window, then fills it by the id tmux printed; foreground selects it", () => {
    const t = mux((cmd) => (cmd[1] === "new-window" ? ok("@7\n") : ok()));
    expect(t.mux.openTab(workspaceTabSpec("w3", self), TabFocus.Foreground).ok).toBe(true);
    expect(t.calls[0]!.slice(0, 8)).toEqual(["tmux", "new-window", "-d", "-P", "-F", "#{window_id}", "-t", "s:"]);
    // the fill and the focus are one chained call
    expect(t.calls).toHaveLength(2);
    expect(t.calls[1]!.slice(-4)).toEqual([";", "select-window", "-t", "@7"]);
    t.calls.length = 0;
    t.mux.openTab(workspaceTabSpec("w3", self), TabFocus.Background);
    expect(t.calls).toHaveLength(2);
    expect(t.calls[1]!.includes("select-window")).toBe(false);
  });

  test("a failed window ends the open without filling it", () => {
    const t = mux(() => ({ ok: false, stdout: "", stderr: "no server" }));
    expect(t.mux.openTab(workspaceTabSpec("w3", self), TabFocus.Background)).toEqual({ ok: false, error: "no server" });
    expect(t.calls).toHaveLength(1);
  });

  test("sessions are named exactly, and `create` starts the server with the generated config", () => {
    const t = mux();
    expect(t.mux.attachCommand("s")).toEqual(["tmux", "attach-session", "-t", "=s"]);
    expect(tmuxMux(recorder().exec, { session: "s", conf: () => "/c.conf" }).createCommand("s", "/l.tmux")).toEqual([
      "tmux", "-f", "/c.conf", "start-server", ";", "source-file", "/l.tmux", ";", "attach-session", "-t", "=s",
    ]);
    t.mux.killSession("s");
    expect(t.calls.at(-1)).toEqual(["tmux", "kill-session", "-t", "=s"]);
  });

  test("inside a session iff $TMUX is set; the pane id is $TMUX_PANE", () => {
    expect(tmuxMux(recorder().exec, { env: { TMUX: "x", TMUX_PANE: "%2" } }).inSession()).toBe(true);
    expect(tmuxMux(recorder().exec, { env: { TMUX: "x", TMUX_PANE: "%2" } }).ownPaneId()).toBe("%2");
    expect(tmuxMux(recorder().exec, { env: {} }).inSession()).toBe(false);
  });

  describe("fitWidths", () => {
    const row = (...f: (string | number)[]) => f.join("|||");

    const noPause = () => {
      const saved = { ...fitPause };
      fitPause.sleep = () => {};

      return () => Object.assign(fitPause, saved);
    };

    const fake = (clients: string, panes: () => string) =>
      recorder((cmd) => (cmd[1] === "list-clients" ? ok(clients) : cmd[1] === "list-panes" ? ok(panes()) : ok()));

    test("sets the sidebar to a quarter and Claude to half the rest, leaving panes already right", () => {
      const restore = noPause();
      let widths = [80, 119, 88, 30];

      const r = fake("200", () =>
        [row("%1", "@1", 200, "sidebar", 0, widths[0]!, 1), row("%2", "@1", 200, "top", 81, widths[1]!, 1), row("%3", "@1", 200, "w · claude", 81, widths[2]!, 1), row("%4", "@1", 200, "w · diff", 170, widths[3]!, 1)].join("\n"),
      );

      const base = r.exec;

      const exec: MuxExec = (cmd) => {
        const out = base(cmd);

        if (cmd[1] === "resize-pane") widths = [50, 149, 74, 74];

        return out;
      };

      tmuxMux(exec, { session: "s" }).fitWidths();
      restore();
      expect(r.calls.filter((c) => c[1] === "resize-pane")).toEqual([["tmux", "resize-pane", "-t", "%1", "-x", "50", ";", "resize-pane", "-t", "%3", "-x", "74"]]);
      // verified once more, found right, and stopped: no churn
      expect(r.calls.filter((c) => c[1] === "list-panes")).toHaveLength(2);
    });

    test("sets the top and turns panels to the rows they asked for, so Claude keeps the rest", () => {
      const restore = noPause();
      let heights = [16, 22];

      // %2 top asks for 3 rows, %5 turns for 5; the window is 60 rows
      const r = fake("200", () =>
        [row("%1", "@1", 200, "sidebar", 0, 50, 1, 60, 60, ""), row("%2", "@1", 200, "top", 51, 149, 1, 60, heights[0]!, 3), row("%5", "@1", 200, "w · turns", 51, 74, 1, 60, heights[1]!, 5), row("%3", "@1", 200, "w · claude", 51, 74, 1, 60, 20, ""), row("%4", "@1", 200, "w · diff", 126, 74, 1, 60, 40, "")].join("\n"),
      );

      const base = r.exec;

      const exec: MuxExec = (cmd) => {
        const out = base(cmd);

        if (cmd[1] === "resize-pane") heights = [3, 5];

        return out;
      };

      tmuxMux(exec, { session: "s" }).fitWidths();
      restore();
      expect(r.calls.filter((c) => c[1] === "resize-pane")).toEqual([["tmux", "resize-pane", "-t", "%2", "-y", "3", ";", "resize-pane", "-t", "%5", "-y", "5"]]);
    });

    test("fitHeights sets only heights in one pass and reports no client as false", () => {
      const panes = () => [row("%1", "@1", 200, "sidebar", 0, 10, 1, 60, 60, ""), row("%2", "@1", 200, "top", 51, 149, 1, 60, 16, 3), row("%3", "@1", 200, "w · claude", 51, 74, 1, 60, 20, "")].join("\n");
      const r = fake("200", panes);
      expect(tmuxMux(r.exec, { session: "s" }).fitHeights()).toBe(true);
      expect(r.calls.filter((c) => c[1] === "resize-pane")).toEqual([["tmux", "resize-pane", "-t", "%2", "-y", "3"]]);
      expect(tmuxMux(fake("", panes).exec, { session: "s" }).fitHeights()).toBe(false);
    });

    test("stops looking again when tmux cannot give a pane the size it was asked for", () => {
      const restore = noPause();
      const r = fake("200", () => [row("%1", "@1", 200, "sidebar", 0, 50, 1, 60, 60, ""), row("%2", "@1", 200, "top", 51, 149, 1, 60, 16, 3), row("%3", "@1", 200, "w · claude", 51, 149, 1, 60, 20, "")].join("\n"));
      tmuxMux(r.exec, { session: "s" }).fitWidths();
      restore();
      expect(r.calls.filter((c) => c[1] === "list-panes")).toHaveLength(2);
    });

    test("does nothing with no client attached, so a detached window's 80 columns never set the layout", () => {
      const r = fake("", () => row("%1", "@1", 80, "sidebar", 0, 5, 1));
      tmuxMux(r.exec, { session: "s" }).fitWidths();
      expect(r.calls.some((c) => c[1] === "resize-pane" || c[1] === "list-panes")).toBe(false);
    });

    test("waits for the shown window to reach the client's width, then fits it", () => {
      const restore = noPause();
      let width = 80;
      let listed = 0;

      const r = recorder((cmd) => {
        if (cmd[1] === "list-clients") return ok("200");

        if (cmd[1] === "list-panes") {
          listed++;

          // the window grows to the client on the third read
          if (listed === 3) width = 200;

          return ok([row("%1", "@1", width, "sidebar", 0, width === 200 ? 50 : 20, 1), row("%3", "@1", width, "w · claude", 51, width === 200 ? 74 : 29, 1), row("%4", "@1", width, "w · diff", 126, width === 200 ? 74 : 29, 1)].join("\n"));
        }

        return ok();
      });

      tmuxMux(r.exec, { session: "s" }).fitWidths();
      restore();
      expect(r.calls.filter((c) => c[1] === "resize-pane")).toEqual([]);
      expect(listed).toBe(3);
    });

    test("gives up after a bounded number of passes when the window never reaches the client's width", () => {
      const restore = noPause();
      const r = fake("200", () => row("%1", "@1", 80, "sidebar", 0, 20, 1));
      tmuxMux(r.exec, { session: "s" }).fitWidths();
      restore();
      expect(r.calls.filter((c) => c[1] === "list-panes")).toHaveLength(fitPause.max);
      expect(r.calls.some((c) => c[1] === "resize-pane")).toBe(false);
    });

    test("resizes nothing when list-panes fails", () => {
      const r = recorder((cmd) => (cmd[1] === "list-clients" ? ok("200") : { ok: false, stdout: "" }));
      tmuxMux(r.exec, { session: "s" }).fitWidths();
      expect(r.calls.some((c) => c[1] === "resize-pane")).toBe(false);
    });
  });

  test("the layout fits widths when a tab is shown, as well as on attach and resize", () => {
    const conf = tmuxConf(self);

    for (const hook of ["client-attached", "client-resized", "after-select-window", "client-session-changed"]) expect(conf).toContain(`set-hook -g ${hook}`);
  });

  test("a pane's wanted rows are kept in a pane option the fit reads", () => {
    const t = mux();
    expect(t.mux.setPaneRows("%2", 4)).toBe(true);
    expect(t.calls.at(-1)?.slice(-5)).toEqual(["-p", "-t", "%2", "@rows", "4"]);
  });
});

describe("tmux layout script", () => {
  const specs = layoutSpecs(["w1"], ["ob", "x y"], { sidebarWidth: 40 });
  const script = layoutScript("workspaces", specs);
  const lines = script.trimEnd().split("\n");
  const w1Index = specs.findIndex((t) => t.name === "w1");

  test("creates the session with @root, adds the other tabs, and selects the first by index", () => {
    expect(lines[0]).toStartWith('"new-session" "-d" "-s" "workspaces" "-n" "@root"');
    expect(lines.filter((l) => l.startsWith('"new-window"')).map((l) => l.split('" "')[5])).toEqual(specs.slice(1).map((t) => t.name));
    expect(lines.at(-1)).toBe('"select-window" "-t" "workspaces:0"');
  });

  test("no command names a window, since tmux cannot address @root by name", () => {
    expect(lines.filter((l) => /workspaces:=/.test(l))).toEqual([]);
    expect(lines.filter((l) => l.startsWith('"split-window"')).every((l) => /"-t" "workspaces:\d"/.test(l))).toBe(true);
  });

  test("each tab gets the sidebar full-height at the left, the top panel above the agent, and titled panes", () => {
    const w1 = lines.filter((l) => l.includes(`workspaces:${w1Index}`));
    expect(w1.map((l) => l.split(" ")[0])).toEqual(['"select-pane"', '"set-option"', '"split-window"', '"select-pane"', '"set-option"', '"select-pane"', '"split-window"', '"select-pane"', '"set-option"', '"select-pane"', '"split-window"', '"select-pane"', '"split-window"', '"select-pane"']);
    // the agent and the diff each get a border row of their own, the diff splits off the agent first, then the top panel spans both
    expect(w1.filter((l) => l.startsWith('"set-option"')).every((l) => l.includes('"-p" "-t"') && l.includes('"pane-border-status" "top"'))).toBe(true);
    expect(w1[2]).toContain('"-h" "-l" "50%"');
    expect(w1[5]).toContain('"-L"');
    expect(w1[6]).toContain('"-b" "-v" "-l" "6"');
    expect(w1[9]).toContain('"-D"');
    expect(w1[10]).toContain('"-f" "-b" "-v" "-l" "3"');
    expect(w1[12]).toContain(`"-f" "-b" "-h" "-l" "${SIDEBAR_PERCENT}%"`);
    expect(w1.filter((l) => l.startsWith('"select-pane"') && !l.includes('"-L"') && !l.includes('"-D"')).map((l) => l.split('"').at(-2))).toEqual(["w1 · claude", "w1 · diff", "w1 · turns", "top", "sidebar"]);
  });

  test("quotes what the shell and tmux would otherwise expand", () => {
    expect(tmuxQuote('a"b$c\\d')).toBe('"a\\"b\\$c\\\\d"');
    expect(script).toContain("'x y' sidebar --ws w1");
  });

  test("is a pure function of its arguments, and empty without tabs", () => {
    expect(layoutScript("workspaces", layoutSpecs(["w1"], ["ob", "x y"], { sidebarWidth: 40 }))).toBe(script);
    expect(layoutScript("workspaces", [])).toBe("");
  });

  test("the server config sets the border's title format but no border row of its own, so only the panes that ask for one lose a row", () => {
    const conf = tmuxConf(["ob"]);
    expect(conf).toContain("set -g pane-border-lines single\n");
    expect(conf).not.toContain("pane-border-status");
    expect(conf).toContain('set -g pane-border-format "╭─ #[bold]#{pane_title}#[nobold] ─╮"\n');
  });

  test("the server config has no prefix, no status bar, extended keys, fixed titles and only Alt root bindings", () => {
    const conf = tmuxConf(["ob"]);

    for (const line of ["set -g prefix None", "set -g status off", "set -g mouse on", "set -s extended-keys always", "set -g allow-set-title off", "set -g base-index 0"]) {
      expect(conf).toContain(`${line}\n`);
    }

    expect(conf.split("\n").filter((l) => l.startsWith("bind -n")).every((l) => l.startsWith("bind -n M-") || l.startsWith("bind -n Wheel") || l === "bind -n C-Space switch-client -T overbridge")).toBe(true);
    expect(conf).toContain('bind -T overbridge m run-shell -b "ob top press m"\n');
    expect(conf).toContain("unbind -n MouseDrag1Border\n");

    for (const hook of ["client-attached", "client-resized", "after-split-window", "after-kill-pane", "after-new-window"]) {
      expect(conf).toContain(`set-hook -g ${hook} "run-shell -b \\"ob widths\\""\n`);
    }

    expect(conf).toContain('bind -n M-3 run-shell -b "ob go 3"');
    expect(conf).toContain('bind -n M-w run-shell -b "ob next"');
  });
});

// The same operations against a real tmux server, on a private socket directory. Skipped where tmux is not installed.
describe.skipIf(!Bun.which("tmux"))("tmuxMux against a real tmux", () => {
  let tmp: string;
  const savedKeys = ["TMUX_TMPDIR", "TMUX", "TMUX_PANE"] as const;
  const saved = { TMUX_TMPDIR: process.env.TMUX_TMPDIR, TMUX: process.env.TMUX, TMUX_PANE: process.env.TMUX_PANE };
  const sleeper = ["sh", "-c", "sleep 60", "x"];
  const restore = (key: keyof typeof saved) => (saved[key] === undefined ? delete process.env[key] : (process.env[key] = saved[key]));

  // Bun's spawn ignores `delete process.env.TMUX`, so the child's environment is built here, with no `$TMUX` and the private socket directory.
  const privateExec: MuxExec = (cmd) => {
    const { TMUX: _session, TMUX_PANE: _pane, ...env } = process.env;

    try {
      const p = Bun.spawnSync({ cmd, env: { ...env, TMUX_TMPDIR: tmp }, stdout: "pipe", stderr: "pipe" });

      return { ok: p.exitCode === 0, stdout: p.stdout.toString().trim(), stderr: p.stderr.toString().trim() };
    } catch {
      return { ok: false, stdout: "" };
    }
  };

  beforeAll(() => {
    // a unix socket path is limited to about 100 bytes, which a long $TMPDIR exceeds
    tmp = mkdtempSync(join(tmpdir().length > 40 ? "/tmp" : tmpdir(), "overbridge-tmux-"));
    process.env.TMUX_TMPDIR = tmp;
    // Inside a tmux session, $TMUX names the socket and tmux ignores TMUX_TMPDIR: every command below would run on the
    // user's own server, and the kill-server in afterAll would end their session.
    delete process.env.TMUX;
    delete process.env.TMUX_PANE;
  });
  afterAll(() => {
    privateExec(["tmux", "kill-server"]);
    savedKeys.forEach(restore);
    rmSync(tmp, { recursive: true, force: true });
  });

  test("a generated layout builds, and every operation works on @-named tabs", () => {
    const script = join(tmp, "layout.tmux");
    const specs = layoutSpecs(["a", "b"], sleeper, { sidebarWidth: 30 });
    const names = specs.map((t) => t.name);
    const [root = "", work = "", ...rest] = names;
    writeFileSync(script, layoutScript("t", specs));
    const mux = tmuxMux(privateExec, { session: "t", env: {} });
    expect(privateExec(["tmux", "-f", "/dev/null", "start-server", ";", "source-file", script]).ok).toBe(true);
    expect(mux.sessionExists("t")).toBe(true);
    expect(mux.tabs()).toEqual(names);

    expect(mux.openTab(workspaceTabSpec("c", sleeper, { sidebarWidth: 30 }), TabFocus.Background).ok).toBe(true);
    expect(mux.tabs().at(-1)).toBe("c");
    expect(mux.currentTab()).toBe(root);

    expect(mux.goToTab(work).ok).toBe(true);
    expect(mux.currentTab()).toBe(work);

    const titles = mux.listPanes().filter((p) => p.tab === "c").map((p) => p.title).sort();
    expect(titles).toEqual(["c · claude", "c · diff", "c · turns", "sidebar", "top"]);

    mux.moveTab("c", 1);
    expect(mux.tabs()).toEqual([root, "c", work, ...rest]);

    const claude = mux.listPanes().find((p) => p.title === "a · claude")!;
    expect(mux.focusPane(claude.id)).toBe(true);
    expect(mux.currentTab()).toBe("a");
    expect(mux.newPane({ anchor: claude.id, direction: "right", title: "a · terminal", cwd: tmp, command: sleeper, closeOnExit: false })).toBe(true);
    const terminal = mux.listPanes().find((p) => p.title === "a · terminal")!;
    expect(mux.closePane(terminal.id)).toBe(true);
    expect(mux.listPanes().some((p) => p.title === "a · terminal")).toBe(false);

    expect(mux.closeTab("c")).toBe(true);
    expect(mux.tabs()).toEqual(names);
    mux.killSession("t");
    expect(mux.sessionExists("t")).toBe(false);
  });
});
