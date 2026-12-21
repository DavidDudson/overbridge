import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { claudeConfigPath, trustFolder } from "../src/claude-trust";
import { root, wsDir } from "../src/paths";

const saved = { ...process.env };
const tmp = mkdtempSync(join(tmpdir(), "overbridge-trust-"));

Object.assign(process.env, { OVERBRIDGE_ROOT: join(tmp, "workspaces"), OVERBRIDGE_NAME: "", CLAUDE_CONFIG_DIR: join(tmp, "claude") });

mkdirSync(join(tmp, "workspaces"), { recursive: true });

mkdirSync(join(tmp, "claude"), { recursive: true });

const readConfig = () => JSON.parse(readFileSync(claudeConfigPath(), "utf8"));
const writeConfig = (cause: unknown) => writeFileSync(claudeConfigPath(), JSON.stringify(cause));

beforeEach(() => rmSync(claudeConfigPath(), { force: true }));

afterAll(() => {
  for (const k of Object.keys(process.env)) {
    if (!(k in saved)) {
      delete process.env[k];
    }
  }

  Object.assign(process.env, saved);
  rmSync(tmp, { recursive: true, force: true });
});

describe("trustFolder", () => {
  test("creates the config when Claude has not written one yet", () => {
    trustFolder(wsDir("a"));
    expect(readConfig()).toEqual({ projects: { [wsDir("a")]: { hasTrustDialogAccepted: true } } });
  });

  test("keeps every other key Claude wrote", () => {
    const other = join(tmp, "elsewhere");
    writeConfig({ numStartups: 3, projects: { [other]: { allowedTools: ["x"] }, [wsDir("a")]: { lastCost: 1 } } });
    trustFolder(wsDir("a"));
    expect(readConfig()).toEqual({
      numStartups: 3,
      projects: { [other]: { allowedTools: ["x"] }, [wsDir("a")]: { lastCost: 1, hasTrustDialogAccepted: true } },
    });
  });

  test("does not rewrite the file when the folder is already trusted", () => {
    const body = JSON.stringify({ projects: { [wsDir("a")]: { hasTrustDialogAccepted: true } } });
    writeFileSync(claudeConfigPath(), body);
    trustFolder(wsDir("a"));
    expect(readFileSync(claudeConfigPath(), "utf8")).toBe(body);
  });

  test.each([
    ["the root itself", () => root()],
    ["a folder outside the root", () => join(tmp, "elsewhere")],
  ])("refuses %s and leaves the file alone", (_, dir) => {
    writeConfig({ projects: {} });
    expect(() => trustFolder(dir())).toThrow("refusing to change Claude trust");
    expect(readConfig()).toEqual({ projects: {} });
  });

  test("leaves a config it cannot parse alone", () => {
    writeFileSync(claudeConfigPath(), "{ not json");
    trustFolder(wsDir("a"));
    expect(readFileSync(claudeConfigPath(), "utf8")).toBe("{ not json");
  });
});
