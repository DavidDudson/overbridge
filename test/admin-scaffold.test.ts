import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ADMIN_ASK } from "../src/admin";
import { AgentKind } from "../src/agent-kind";
import { createWorkspace } from "../src/commands";
import { scaffold, workspaceSettingsPath } from "../src/scaffold";
import { isAdminWorkspace } from "../src/request-cmd";
import { withState } from "../src/state";
import { zeroCommentsMarker } from "../src/zero-comments-nudge";

let tmp: string;
const saved = { ...process.env };

beforeAll(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-admin-"));
  Object.assign(process.env, { OVERBRIDGE_ROOT: join(tmp, "workspaces"), OVERBRIDGE_NAME: "" });
  createWorkspace("plain", [], AgentKind.Claude);
  createWorkspace("admin-home", [], AgentKind.Claude);
  withState((s) => {
    s.workspaces["admin-home"]!.admin = { since: "x" };
  });
});

afterAll(() => {
  for (const k of Object.keys(process.env)) if (!(k in saved)) delete process.env[k];
  Object.assign(process.env, saved);
  rmSync(tmp, { recursive: true, force: true });
});

const permissions = (ws: string): { allow?: string[]; ask?: string[] } => {
  scaffold(ws);

  return JSON.parse(readFileSync(workspaceSettingsPath(ws), "utf8")).permissions;
};

describe("admin workspace settings", () => {
  test("asks before every write, commit and push, and a plain workspace does not", () => {
    expect(permissions("admin-home").ask).toEqual([...ADMIN_ASK]);
    expect(permissions("plain").ask).toBeUndefined();
  });

  test("the zero-comments marker follows the workspace's mode on every scaffold", () => {
    const marker = zeroCommentsMarker(join(process.env.OVERBRIDGE_ROOT!, ".overbridge"), "plain");

    scaffold("plain");
    expect(existsSync(marker)).toBe(false);
    withState((s) => {
      s.workspaces.plain!.zeroComments = true;
    });
    scaffold("plain");
    expect(existsSync(marker)).toBe(true);
    withState((s) => {
      s.workspaces.plain!.zeroComments = false;
    });
    scaffold("plain");
    expect(existsSync(marker)).toBe(false);
  });

  test("points Claude's scratchpad at the workspace scratch folder the guard lets it write", () => {
    scaffold("plain");
    const env = JSON.parse(readFileSync(workspaceSettingsPath("plain"), "utf8")).env;

    expect(env.CLAUDE_CODE_TMPDIR).toBe(join(realpathSync(process.env.OVERBRIDGE_ROOT!), ".overbridge", "tmp", "plain"));
    expect(env.CLAUDE_CODE_TMPDIR).toBe(env.TMPDIR);
  });

  test("state marks only the admin workspace, and an unreadable state counts as admin", () => {
    expect(isAdminWorkspace("admin-home")).toBe(true);
    expect(isAdminWorkspace("plain")).toBe(false);
    expect(isAdminWorkspace(undefined)).toBe(false);
  });
});
