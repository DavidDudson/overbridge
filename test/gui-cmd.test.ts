import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { BUILTIN_GUI_DEFAULT, guiDefault, guiEnabled, guiTheme } from "../src/config";
import { chooseUp, resolveGui } from "../src/gui-cmd";
import { reposFile } from "../src/paths";

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-gui-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  if (savedRoot === undefined) delete process.env.OVERBRIDGE_ROOT;
  else process.env.OVERBRIDGE_ROOT = savedRoot;
  rmSync(tmp, { recursive: true, force: true });
});

test("the GUI is off unless repos.toml turns it on", () => {
  expect(guiEnabled()).toBe(false);
  writeFileSync(reposFile(), "[gui]\nenabled = true\n");
  expect(guiEnabled()).toBe(true);
  writeFileSync(reposFile(), "[gui]\nenabled = false\n");
  expect(guiEnabled()).toBe(false);
});

test("a non-boolean gui.enabled is refused", () => {
  writeFileSync(reposFile(), '[gui]\nenabled = "yes"\n');
  expect(() => guiEnabled()).toThrow();
});

test("gui.default falls back to the built-in default and refuses a non-boolean", () => {
  expect(guiDefault()).toBe(BUILTIN_GUI_DEFAULT);
  writeFileSync(reposFile(), "[gui]\ndefault = true\n");
  expect(guiDefault()).toBe(true);
  writeFileSync(reposFile(), '[gui]\ndefault = "yes"\n');
  expect(() => guiDefault()).toThrow();
});

test("a bare up opens the GUI only when it is the default and can run", () => {
  const run = { kind: "run", bin: "ob-gui" } as const;

  const cases: { defaultOn: boolean; launch: Parameters<typeof chooseUp>[1]; expected: ReturnType<typeof chooseUp> }[] = [
    { defaultOn: false, launch: run, expected: "tmux" },
    { defaultOn: false, launch: { kind: "disabled" } as const, expected: "tmux" },
    { defaultOn: true, launch: run, expected: "gui" },
    { defaultOn: true, launch: { kind: "disabled" } as const, expected: "fallback" },
    { defaultOn: true, launch: { kind: "missing" } as const, expected: "fallback" },
  ];

  for (const { defaultOn, launch, expected } of cases) expect(chooseUp(defaultOn, launch)).toBe(expected);
});

test("gui.theme is the path of a theme file, or unset for Darcula", () => {
  expect(guiTheme()).toBeUndefined();
  writeFileSync(reposFile(), '[gui]\ntheme = "/x/theme.json"\n');
  expect(guiTheme()).toBe("/x/theme.json");
  writeFileSync(reposFile(), "[gui]\ntheme = 3\n");
  expect(() => guiTheme()).toThrow();
});

test.each([
  { enabled: false, env: { OVERBRIDGE_GUI_BIN: "/x/ob-gui" }, path: "/bin/ob-gui", want: { kind: "disabled" } },
  { enabled: true, env: {}, path: null, want: { kind: "missing" } },
  { enabled: true, env: {}, path: "/bin/ob-gui", want: { kind: "run", bin: "/bin/ob-gui" } },
  { enabled: true, env: { OVERBRIDGE_GUI_BIN: "/x/ob-gui" }, path: "/bin/ob-gui", want: { kind: "run", bin: "/x/ob-gui" } },
  { enabled: true, env: {}, path: "/bin/ob-gui", next: "/opt/ob/ob-gui", want: { kind: "run", bin: "/opt/ob/ob-gui" } },
  { enabled: true, env: { OVERBRIDGE_GUI_BIN: "/x/ob-gui" }, path: null, next: "/opt/ob/ob-gui", want: { kind: "run", bin: "/x/ob-gui" } },
])("resolves $want.kind when enabled=$enabled", ({ enabled, env, path, next, want }) => {
  expect(resolveGui(enabled, env, () => path, () => next ?? null)).toEqual(want);
});
