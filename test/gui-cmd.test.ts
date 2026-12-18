import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { guiEnabled, guiTheme } from "../src/config";
import { resolveGui } from "../src/gui-cmd";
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
])("resolves $want.kind when enabled=$enabled", ({ enabled, env, path, want }) => {
  expect(resolveGui(enabled, env, () => path)).toEqual(want);
});
