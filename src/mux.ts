import { join } from "node:path";
import type { TabSpec } from "./layout";
import { activeIsStale, type HeightStep, type PaneBox, planHeights, planWidths, type WidthStep } from "./pane-widths";
import { metaDir, sessionName as configuredSession } from "./paths";
import { tabFill, tabOpen } from "./tmux-layout";
import { recordRender, STATS_ENV } from "./render-stats";
import { run, shellQuote } from "./util";

/** Runs one multiplexer command; tests pass a fake to see the calls without a session. */
export type MuxExec = (cmd: string[]) => { ok: boolean; stdout: string; stderr?: string };

/** A pane as the multiplexer lists it. `id` is what `focusPane` and `closePane` take back. */
export interface MuxPane {
  id: string;
  title: string;
  tab: string;
  exited: boolean;
}

/** tmux `split-window` flags for each direction a pane can open in. */
const SPLIT_FLAGS: Record<NewPane["direction"], string[]> = { down: ["-v"], left: ["-h", "-b"], right: ["-h"] };

export interface NewPane {
  /** The pane the new one opens beside. */
  anchor: string;
  direction: "right" | "down" | "left";
  title: string;
  cwd: string;
  /** Empty: the multiplexer's default shell. */
  command: string[];
  /** Close the pane when its command exits (tmux always does). */
  closeOnExit: boolean;
  /** Open as an overlay on top of the tab (a tmux popup) instead of a split. */
  floating?: boolean;
  /** The new pane's share of the split, such as `75%`; unset splits evenly. */
  size?: string;
}

/** Where focus ends up after a tab opens: back on the tab you were on, or on the new tab. */
export const TabFocus = { Background: "background", Foreground: "foreground" } as const;

export type TabFocus = (typeof TabFocus)[keyof typeof TabFocus];

export interface MuxResult {
  ok: boolean;
  error?: string;
}

/**
 * Everything overbridge asks of the terminal multiplexer. Names are exact tab names; the backend does its own
 * quoting and parsing, so no other module knows tmux's command line or its output format.
 */
export interface Mux {
  /** Whether this process runs inside the multiplexer's session. */
  inSession(): boolean;
  /** The session's name, so two sessions never share a history. */
  sessionName(): string;
  /** This process's own pane id, as `listPanes` reports it. */
  ownPaneId(): string | undefined;
  /** Tab names in the multiplexer's order; empty when it cannot say. */
  tabs(): string[];
  /** The focused tab; undefined when it cannot say. */
  currentTab(): string | undefined;
  /** Tab order and focused tab from one multiplexer call, for the shared view every pane polls. */
  view(): { tabs: string[]; focused?: string };
  /** Focus the tab `name`, and `pane` in it when given, in one step so the screen repaints once. */
  goToTab(name: string, pane?: string): MuxResult;
  /** Open `spec` as a new tab. Foreground leaves it focused; background returns focus to the tab you were on. */
  openTab(spec: TabSpec, focus: TabFocus): MuxResult;
  /** Close the tab named `name`, whichever tab has focus. */
  closeTab(name: string): boolean;
  /** Move the tab named `name` to position `index` (0-based), shifting the tabs between. */
  moveTab(name: string, index: number): void;
  listPanes(): MuxPane[];
  focusPane(id: string): boolean;
  closePane(id: string): boolean;
  /** Replace what pane `id` runs with `command`, keeping the pane, its title and its place; whatever ran there is killed. */
  respawnPane(id: string, command: string[]): boolean;
  /** Record the content rows pane `id` wants (the top and turns panels); `fitHeights` or `fitWidths` then sets its height to them. */
  setPaneRows(id: string, rows: number): boolean;
  /** One pass that sets the heights panes asked for, with no sleeping and no width changes, so a pane may call it while drawing. False when it could not read the layout (no client attached yet). */
  fitHeights(): boolean;
  /**
   * Put the sidebar at its share of each tab, the Claude and diff panes at an even split of the rest, and the top and turns
   * panels at the rows they asked for (Claude takes the height that is left). Fits only windows
   * already as wide as the attached client, re-reads and retries while the shown window is still resizing or a step did not
   * take, and touches nothing that already has its width.
   */
  fitWidths(): void;
  /** Type `text` into pane `id` as one paste, then press Enter, as if the user had sent it. */
  sendText(id: string, text: string): boolean;
  newPane(req: NewPane): boolean;
  /** Whether the named session is running. */
  sessionExists(name: string): boolean;
  /** Whether the CLI reaches session `name` and it is running; undefined when the check itself failed. */
  sessionRunning(name: string): boolean | undefined;
  killSession(name: string): void;
  /** The command that attaches to `name`. */
  attachCommand(name: string): string[];
  /** The command that creates the session `name` from the generated `layout` file and attaches to it. */
  createCommand(name: string, layout: string): string[];
}

/** `run`, but a missing binary reads as a failed call, the same as running outside a session. */
const safeExec: MuxExec = (cmd) => {
  try {
    return run(cmd);
  } catch {
    return { ok: false, stdout: "" };
  }
};

/** Pause between a paste and its Enter, so the agent's TUI has taken the paste in before it is submitted. */
export const sendPause = { ms: 150, sleep: (ms: number) => Bun.sleepSync(ms) };

/** Pause between `fitWidths` passes, so tmux has applied a resize before the widths are read again. */
export const fitPause = { ms: 150, max: 8, sleep: (ms: number) => Bun.sleepSync(ms) };

const settle = () => {
  sendPause.sleep(sendPause.ms);

  return true;
};

const lines = (text: string) => text.split("\n").map((s) => s.trim()).filter(Boolean);

/** Joins tmux commands into one argv with `;` between them, so one process runs them all and stops at the first failure. */
const chain = (cmds: string[][]): string[] => cmds.flatMap((c, i) => (i ? [";", ...c] : c));

const result = (r: { ok: boolean; stdout: string; stderr?: string }): MuxResult => (r.ok ? { ok: true } : { ok: false, error: r.stderr || r.stdout });

/** Between the fields of one `-F` row; pane titles contain spaces and dots, so a space would not do. */
const SEP = "|||";

export interface TmuxOptions {
  session?: string;
  env?: Record<string, string | undefined>;
  /** The tmux config `createCommand` starts the server with. */
  conf?: () => string;
}

interface TmuxCtx {
  tmux: (...args: string[]) => ReturnType<MuxExec>;
  session: string;
  windowRows: () => { id: string; name: string; active: boolean }[] | undefined;
  windows: () => { id: string; name: string; active: boolean }[];
  windowId: (name: string) => string | undefined;
}

/** The tmux backend: `-F` formats for every value, window ids for every target. */
export function tmuxMux(exec: MuxExec = safeExec, opts: TmuxOptions = {}): Mux {
  const env = opts.env ?? process.env;
  const session = opts.session ?? configuredSession();
  const ctx = tmuxContext(exec, session);

  return {
    inSession: () => !!env.TMUX,
    sessionName: () => session,
    ownPaneId: () => env.TMUX_PANE,
    ...tabOps(ctx),
    ...paneOps(ctx),
    ...sessionOps(ctx.tmux, opts),
  };
}

/** The tmux calls every backend part shares, and the list of windows. */
function tmuxContext(exec: MuxExec, session: string): TmuxCtx {
  const tmux = (...args: string[]) => exec(["tmux", ...args]);

  const windowRows = () => {
    const r = tmux("list-windows", "-t", `=${session}`, "-F", `#{window_id}${SEP}#{window_name}${SEP}#{window_active}`);

    return r.ok ? lines(r.stdout).map((l) => ({ id: l.split(SEP)[0]!, name: l.split(SEP)[1] ?? "", active: l.split(SEP)[2] === "1" })) : undefined;
  };

  const windows = () => windowRows() ?? [];

  // windows are addressed by id: a name starting with `@` (an orchestration tab) reads as a window id even after `=`
  const windowId = (name: string) => windows().find((w) => w.name === name)?.id;

  return { tmux, session, windowRows, windows, windowId };
}

type TabOps = Pick<Mux, "tabs" | "view" | "currentTab" | "goToTab" | "openTab" | "closeTab" | "moveTab">;

function tabOps({ tmux, session, windowRows, windows, windowId }: TmuxCtx): TabOps {
  return {
    tabs: () => windows().map((w) => w.name),
    view() {
      const all = windowRows();

      if (!all) return { tabs: [] };
      const focused = all.find((w) => w.active)?.name;

      return focused === undefined ? { tabs: all.map((w) => w.name) } : { tabs: all.map((w) => w.name), focused };
    },
    currentTab() {
      const r = tmux("display-message", "-p", "-t", `=${session}:`, "#{window_name}");

      return r.ok ? r.stdout.trim() || undefined : undefined;
    },
    goToTab(name, pane) {
      const id = windowId(name);

      if (id === undefined) return { ok: false, error: `no tab ${name}` };
      // one tmux call with `;` between the commands: separate processes repaint the screen once each, which flickers
      const select = ["select-window", "-t", id];

      if (pane === undefined) return result(tmux(...select));
      const both = tmux(...select, ";", "select-pane", "-t", pane);

      // a stale pane id must not undo the switch: go to the tab alone
      return both.ok ? { ok: true } : result(tmux(...select));
    },
    openTab(spec, focus) {
      const opened = tmux(...tabOpen(session, spec, { first: false, printId: true }));

      if (!opened.ok) return result(opened);
      const id = opened.stdout.trim();

      // the whole fill (and the focus) is one tmux call: a process per split, title and border cost a spawn each
      const fill = tabFill(id, spec);

      return result(tmux(...chain(focus === TabFocus.Foreground ? [...fill, ["select-window", "-t", id]] : fill)));
    },
    closeTab(name) {
      const id = windowId(name);

      return id !== undefined && tmux("kill-window", "-t", id).ok;
    },
    moveTab(name, index) {
      const order = windows().map((w) => w.id);
      const id = windowId(name);

      if (id === undefined) return;

      const swaps: string[][] = [];

      for (let at = order.indexOf(id); at > index; at--) swaps.push(["swap-window", "-d", "-s", id, "-t", order[at - 1]!]);

      if (!swaps.length || tmux(...chain(swaps)).ok) return;

      // a window closed mid-batch and tmux skipped the rest: read the order as it is now and finish from there, one swap at a time
      const live = windows().map((w) => w.id);

      for (let at = live.indexOf(id); at > index; at--) {
        tmux("swap-window", "-d", "-s", id, "-t", live[at - 1]!);
        [live[at - 1], live[at]] = [live[at]!, live[at - 1]!];
      }
    },
  };
}

type PaneOps = Pick<Mux, "listPanes" | "focusPane" | "closePane" | "respawnPane" | "setPaneRows" | "fitWidths" | "fitHeights" | "sendText" | "newPane">;

function paneOps({ tmux, session }: TmuxCtx): PaneOps {
  /** The attached client's width and every pane of the session, or undefined with no client yet (its attach runs the fit again; a detached window's 80 columns would drift) or no list. */
  const readBoxes = (): { clientWidth: number; boxes: PaneBox[] } | undefined => {
    const c = tmux("list-clients", "-t", `=${session}`, "-F", "#{client_width}");
    const clientWidth = c.ok ? Math.max(0, ...lines(c.stdout).map(Number).filter(Number.isFinite)) : 0;

    if (!clientWidth) return undefined;
    const r = tmux("list-panes", "-s", "-t", `=${session}`, "-F", ["#{pane_id}", "#{window_id}", "#{window_width}", "#{pane_title}", "#{pane_left}", "#{pane_width}", "#{window_active}", "#{window_height}", "#{pane_height}", "#{@rows}"].join(SEP));

    if (!r.ok) return undefined;

    const boxes: PaneBox[] = lines(r.stdout).map((l) => {
      const [id = "", window = "", windowWidth = "0", title = "", left = "0", width = "0", active = "0", windowHeight = "0", height = "0", rows = ""] = l.split(SEP);
      const box: PaneBox = { id, window, windowWidth: Number(windowWidth), title, left: Number(left), width: Number(width), active: active === "1", windowHeight: Number(windowHeight), height: Number(height) };

      if (rows) box.wantRows = Number(rows);

      return box;
    });

    return { clientWidth, boxes };
  };

  /** One call for the steps; one that fails (a pane that just closed) ends the chain, so the rest run one by one. */
  const applySteps = (steps: (WidthStep | HeightStep)[]) => {
    const resizes = steps.map((step) => ("width" in step ? ["resize-pane", "-t", step.id, "-x", String(step.width)] : ["resize-pane", "-t", step.id, "-y", String(step.height)]));

    if (resizes.length && !tmux(...chain(resizes)).ok) for (const r of resizes) tmux(...r);
  };

  return {
    listPanes() {
      const r = tmux("list-panes", "-s", "-t", `=${session}`, "-F", ["#{pane_id}", "#{window_name}", "#{pane_title}", "#{pane_dead}"].join(SEP));

      if (!r.ok) return [];

      return lines(r.stdout).map((l) => {
        const [id = "", tab = "", title = "", dead = "0"] = l.split(SEP);

        return { id, tab, title, exited: dead === "1" };
      });
    },
    focusPane: (id) => tmux("select-window", "-t", id).ok && tmux("select-pane", "-t", id).ok,
    closePane: (id) => tmux("kill-pane", "-t", id).ok,
    respawnPane: (id, command) => tmux("respawn-pane", "-k", "-t", id, command.map(shellQuote).join(" ")).ok,
    setPaneRows: (id, rows) => tmux("set-option", "-p", "-t", id, "@rows", String(rows)).ok,
    fitWidths() {
      let previous = "";

      for (let pass = 0; pass < fitPause.max; pass++) {
        const read = readBoxes();

        if (!read) return;
        const { clientWidth, boxes } = read;
        const steps = [...planWidths(boxes, clientWidth), ...planHeights(boxes, clientWidth)];

        applySteps(steps);

        // done once nothing was set and the shown window is as wide as the client; else look again after tmux applies it
        if (!steps.length && !activeIsStale(boxes, clientWidth)) return;

        // the same steps again: tmux cannot give a pane that size (a short window), so another pass changes nothing
        const key = JSON.stringify(steps);

        if (steps.length && key === previous) return;
        previous = key;
        fitPause.sleep(fitPause.ms);
      }
    },
    fitHeights() {
      const read = readBoxes();

      if (!read) return false;
      applySteps(planHeights(read.boxes, read.clientWidth));

      return true;
    },
    sendText: (id, text) => tmux("send-keys", "-t", id, "-l", "--", text).ok && settle() && tmux("send-keys", "-t", id, "Enter").ok,
    newPane(req) {
      if (req.floating) return tmux("display-popup", "-E", "-w", "90%", "-h", "90%", "-T", req.title, "-d", req.cwd, req.command.map(shellQuote).join(" ")).ok;
      const args = ["split-window", "-P", "-F", "#{pane_id}", "-t", req.anchor, ...SPLIT_FLAGS[req.direction], ...(req.size ? ["-l", req.size] : []), "-c", req.cwd];

      if (req.command.length) args.push(req.command.map(shellQuote).join(" "));
      const r = tmux(...args);

      if (!r.ok) return false;
      tmux("select-pane", "-t", r.stdout.trim(), "-T", req.title);

      return true;
    },
  };
}

type SessionOps = Pick<Mux, "sessionExists" | "sessionRunning" | "killSession" | "attachCommand" | "createCommand">;

function sessionOps(tmux: TmuxCtx["tmux"], opts: TmuxOptions): SessionOps {
  return {
    sessionExists: (name) => tmux("has-session", "-t", `=${name}`).ok,
    // has-session also fails with no server running, which means the session is not running either
    sessionRunning: (name) => tmux("has-session", "-t", `=${name}`).ok,
    killSession: (name) => void tmux("kill-session", "-t", `=${name}`),
    attachCommand: (name) => ["tmux", "attach-session", "-t", `=${name}`],
    createCommand: (name, layout) => ["tmux", ...(opts.conf ? ["-f", opts.conf()] : []), "start-server", ";", "source-file", layout, ";", "attach-session", "-t", `=${name}`],
  };
}

/** `exec` that records each tmux spawn (subcommand and time, never arguments) when render stats are on. */
export function metered(exec: MuxExec, env: Record<string, string | undefined> = process.env, clock: () => number = () => performance.now()): MuxExec {
  return (cmd) => {
    const start = clock();
    const r = exec(cmd);
    recordRender({ kind: "tmux", sub: (cmd[1] === "-f" ? cmd[3] : cmd[1]) ?? "?", ms: Math.round((clock() - start) * 10) / 10, ok: r.ok }, env);

    return r;
  };
}

/** Where `up` writes the tmux config for the server it starts. */
export const tmuxConfPath = () => join(metaDir(), "tmux.conf");

/** Where `up` writes the generated layout script. */
export const layoutPath = () => join(metaDir(), "layout.tmux");

/**
 * The multiplexer for this process. Outside its session (a window-manager key) it reaches the session by name,
 * so `overbridge go` works from anywhere.
 */
export function defaultMux(env: Record<string, string | undefined> = process.env, exec: MuxExec = safeExec): Mux {
  return tmuxMux(env[STATS_ENV] ? metered(exec, env) : exec, { env, conf: tmuxConfPath });
}
