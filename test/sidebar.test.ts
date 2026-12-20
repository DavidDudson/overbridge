import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { type MuxExec, tmuxMux } from "../src/mux";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentStateFile, glyphFor, readAgentState, UNKNOWN_GLYPH } from "../src/agent-state";
import { Motion, sidebarMotion, sidebarWidth } from "../src/config";
import { SIDEBAR_WIDTH } from "../src/layout";
import { metaDir, reposFile } from "../src/paths";
import { FooterKind, runStart, switchTab } from "../src/sidebar";
import { stripConventional, sidebarLabel } from "../src/top";
import type { Finished } from "../src/child";

const WINDOWS = "@1|||w1\n@2|||w2\n@3|||w3";
const tmux = (exec: MuxExec) => tmuxMux(exec, { session: "s", env: { TMUX: "1" } });

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-sidebar-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
  rmSync(tmp, { recursive: true, force: true });
});

describe("agent state", () => {
  test("glyphs for known states, a dot for none", () => {
    expect(glyphFor("busy")).toBe("󰓦");
    expect(glyphFor("waiting")).toBe("󰋗");
    expect(glyphFor("bg")).toBe("󰔟");
    expect(glyphFor(undefined)).toBe(UNKNOWN_GLYPH);
  });

  test("reads the recorded state, ignoring junk", () => {
    expect(readAgentState("w1")).toBeUndefined();
    mkdirSync(join(metaDir(), "agent"), { recursive: true });
    writeFileSync(agentStateFile("w1"), JSON.stringify({ state: "waiting", at: Date.now() }));
    expect(readAgentState("w1")).toBe("waiting");
    writeFileSync(agentStateFile("w1"), JSON.stringify({ state: "nonsense" }));
    expect(readAgentState("w1")).toBeUndefined();
    writeFileSync(agentStateFile("w1"), "not json");
    expect(readAgentState("w1")).toBeUndefined();
  });
});

describe("switchTab", () => {
  test("goes to the tab, then focuses its sidebar when known", () => {
    const calls: string[][] = [];

    const record = tmux((c) => {
      calls.push(c);

      return { ok: true, stdout: WINDOWS };
    });

    const moves = () => calls.filter((c) => c[1] !== "list-windows");

    expect(switchTab("w2", record)).toBe(true);
    expect(moves()).toEqual([["tmux", "select-window", "-t", "@2"]]);

    mkdirSync(join(metaDir(), "sidebars"), { recursive: true });
    writeFileSync(join(metaDir(), "sidebars", "w2"), "7\n");
    calls.length = 0;
    switchTab("w2", record);
    expect(moves()).toEqual([["tmux", "select-window", "-t", "@2", ";", "select-pane", "-t", "7"]]);
  });

  test("fails only when the tab switch fails, not when its sidebar already has focus", () => {
    mkdirSync(join(metaDir(), "sidebars"), { recursive: true });
    writeFileSync(join(metaDir(), "sidebars", "w2"), "7\n");
    expect(switchTab("w2", tmux((c) => ({ ok: !c.includes("select-pane"), stdout: WINDOWS })))).toBe(true);
    expect(switchTab("w2", tmux(() => ({ ok: false, stdout: "" })))).toBe(false);
  });
});

describe("sidebar width", () => {
  test("defaults, reads the global config, and rejects nonsense", () => {
    expect(sidebarWidth()).toBe(SIDEBAR_WIDTH);
    writeFileSync(reposFile(), "[sidebar]\nwidth = 36\n");
    expect(sidebarWidth()).toBe(36);
    writeFileSync(reposFile(), "[sidebar]\nwidth = 3\n");
    expect(() => sidebarWidth()).toThrow("sidebar.width must be an integer from 12 to 200");
    writeFileSync(reposFile(), '[sidebar]\nwidth = "wide"\n');
    expect(() => sidebarWidth()).toThrow("sidebar.width");
  });
});

describe("sidebarLabel", () => {
  test("drops the item id and a conventional prefix", () => {
    expect(sidebarLabel("w1", { headline: "ENG-12 feat(top): add dark mode", title: "feat(top): add dark mode" })).toBe("add dark mode");
    expect(sidebarLabel("w1", { headline: "12 Fix!: login loop" })).toBe("login loop");
    expect(sidebarLabel("w1", { title: "Refactor the parser" })).toBe("Refactor the parser");
  });
  test("falls back to the workspace name without a title, and keeps a title that is only a prefix", () => {
    expect(sidebarLabel("w1", {})).toBe("w1");
    expect(sidebarLabel("w1", { headline: "12" })).toBe("w1");
    expect(stripConventional("fix:")).toBe("fix:");
  });
});

describe("runStart", () => {
  const spawner = (result: Finished) => {
    const calls: string[][] = [];

    return { calls, spawn: async (cmd: string[]) => (calls.push(cmd), result) };
  };

  test("runs overbridge start with the repo and id, and returns to idle on success", async () => {
    const s = spawner({ code: 0, stderr: "ENG-1 already exists; switching to it\n" });
    expect(await runStart("web-monorepo", "ENG-1", s.spawn)).toEqual({ kind: FooterKind.Idle });
    expect(s.calls[0]!.slice(-3)).toEqual(["start", "web-monorepo", "ENG-1"]);
  });

  test("a failed start shows the last stderr line without the CLI prefix", async () => {
    const s = spawner({ code: 1, stderr: "fetching\noverbridge: 79: not found in github\n\n" });
    expect(await runStart("overbridge", "79", s.spawn)).toEqual({ kind: FooterKind.Error, message: "79: not found in github" });
  });

  test("a failure with no stderr names the command and exit code", async () => {
    expect(await runStart("x", "1", spawner({ code: 2, stderr: "" }).spawn)).toEqual({ kind: FooterKind.Error, message: "overbridge start x 1 failed with exit code 2" });
  });

  test("a spawn that throws becomes an error footer, not a crash", async () => {
    const footer = await runStart("x", "1", async () => {
      throw new Error("ENOENT");
    });

    expect(footer).toEqual({ kind: FooterKind.Error, message: "could not run overbridge start: ENOENT" });
  });
});

describe("sidebar motion", () => {
  test("defaults, reads repos.toml and rejects nonsense", () => {
    expect(sidebarMotion()).toBe(Motion.WhileActive);
    writeFileSync(reposFile(), '[sidebar]\nmotion = "off"\n');
    expect(sidebarMotion()).toBe(Motion.Off);
    writeFileSync(reposFile(), '[sidebar]\nmotion = "always"\n');
    expect(() => sidebarMotion()).toThrow("sidebar.motion must be one of");
  });
});
