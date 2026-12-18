import { describe, expect, test } from "bun:test";
import { parseConfig, type ButtonSpec } from "../src/project-config";
import {
  type ActDeps,
  activate,
  buttonEnv,
  buttons,
  buttonUrl,
  type CustomButton,
  parseButtonStatus,
  type TopSnapshot,
} from "../src/top";

const spec = (over: Partial<ButtonSpec> = {}): ButtonSpec => ({ id: "b", label: "🎨 Chromatic", side: "right", url: "https://c/{branch}", ...over });

const custom = (over: Partial<CustomButton> = {}): CustomButton => ({
  repo: "app",
  spec: spec(),
  dir: "/w/w1/app",
  env: buttonEnv("w1", "app", { branch: "feat/x y", pr: 7 }, "ENG-9"),
  ...over,
});

const snap = (customs: CustomButton[]): TopSnapshot => ({ ws: "w1", dir: "/w/w1", links: [], apps: [], custom: customs });

describe("config", () => {
  const err = (yaml: string) => {
    try {
      parseConfig(yaml, "f.yml");
    } catch (e) {
      return e instanceof Error ? e.message : String(e);
    }

    return "";
  };

  test("a repo's own overbridge.yml can't declare buttons", () => {
    expect(err("buttons:\n  - { id: a, label: A, run: x }\n")).toContain("buttons: only allowed in the root config.yml");
  });
});

describe("parseButtonStatus", () => {
  test("reads JSON text and colour, or the first line as text", () => {
    expect(parseButtonStatus('{"text":"3 changes","color":"yellow"}\n')).toEqual({ text: "3 changes", color: "yellow" });
    expect(parseButtonStatus('{"color":"mauve","text":""}')).toEqual({});
    expect(parseButtonStatus("passed\nmore detail")).toEqual({ text: "passed" });
    expect(parseButtonStatus("{not json")).toEqual({ text: "{not json" });
    expect(parseButtonStatus("  \n")).toEqual({});
  });
});

describe("buttonUrl", () => {
  test("fills and encodes the placeholders", () => {
    expect(buttonUrl("https://c/{repo}/{branch}?pr={pr}&ws={ws}&item={item}", custom().env)).toBe("https://c/app/feat%2Fx%20y?pr=7&ws=w1&item=ENG-9");
  });

  test("an unknown item fills in empty", () => {
    expect(buttonUrl("https://c/{item}", buttonEnv("w1", "app", { branch: "main" }))).toBe("https://c/");
  });
});

describe("buttons", () => {
  test("go to their side, with the status text and colour, and no key", () => {
    const out = buttons(snap([custom({ state: { text: "2 changes", color: "yellow" } }), custom({ spec: spec({ id: "c", label: "Docs", side: "left" }) })]));
    const mine = out.filter((b) => b.action.kind === "custom");
    expect(mine.map((b) => [b.label, b.side, b.color, b.key])).toEqual([
      ["🎨 Chromatic: 2 changes", "right", "yellow", undefined],
      ["Docs", "left", undefined, undefined],
    ]);
  });

  test("name their repo when the workspace has more than one", () => {
    const out = buttons(snap([custom(), custom({ repo: "infra" })]));
    expect(out.filter((b) => b.action.kind === "custom").map((b) => b.label)).toEqual(["app 🎨 Chromatic", "infra 🎨 Chromatic"]);
  });

  test("pressing one opens its URL or runs its command in the worktree", () => {
    const calls: string[] = [];

    const deps: ActDeps = {
      open: (u) => void calls.push(`open ${u}`),
      run: (cmd, dir, env) => void calls.push(`run ${cmd} in ${dir} branch=${env.OVERBRIDGE_BRANCH}`),
      spawn: () => undefined,
      start: () => undefined,
      stop: () => undefined,
      pane: () => undefined,
      cleanup: () => undefined,
      ready: () => undefined,
      merge: () => undefined,
    };

    activate({ label: "u", action: { kind: "custom", button: custom() } }, deps);
    activate({ label: "r", action: { kind: "custom", button: custom({ spec: spec({ url: undefined, run: "make docs" }) }) } }, deps);
    activate({ label: "s", action: { kind: "custom", button: custom({ spec: spec({ url: undefined, status: "x" }) }) } }, deps);
    expect(calls).toEqual(["open https://c/feat%2Fx%20y", "run make docs in /w/w1/app branch=feat/x y"]);
  });
});
