import { describe, expect, test } from "bun:test";
import { frozenRows } from "../src/frozen";
import { type Blocked, blockedLabel, IceboxReason, type WorkspaceBlocked, iceboxLabel, iceboxReason, type State, type WorkspaceState } from "../src/state";

const SINCE = "2026-01-01T00:00:00.000Z";
const blocked: WorkspaceBlocked = { on: { ws: "api", repo: "app", branch: "feat/api", pr: 7 } };

const ws = (extra: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: SINCE, repos: { app: { branch: "feat/x" } }, ...extra });
const frozen = (b?: Blocked): WorkspaceState => ws({ iceboxed: { since: SINCE, blocked: b } });

// SAFETY: these tests read only `workspaces`; the other State fields are never touched.
const stateOf = (workspaces: Record<string, WorkspaceState>): State => ({ workspaces }) as State;

describe("blocker details", () => {
  test("labels say what it waits on, or that the blocker went", () => {
    expect(blockedLabel(blocked)).toBe("blocked on api (app:feat/api #7)");
    expect(blockedLabel({ ...blocked, gone: { at: SINCE, why: "x" } })).toBe("blocker api removed, not merged");
  });
  test("the frozen view lists the block next to the claims", () => {
    const rows = frozenRows(stateOf({ plain: frozen(), waits: frozen(blocked) }));
    expect(rows.find((r) => r.ws === "plain")?.why).toBe("frozen");
    expect(rows.find((r) => r.ws === "waits")?.why).toBe("blocked on api (app:feat/api #7)");
  });
  test("iceboxLabel names the reason; an older record with no reason reads as frozen or blocked", () => {
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Paused })).toBe("paused");
    expect(iceboxLabel({ since: SINCE })).toBe("frozen");
    expect(iceboxReason({ since: SINCE, blocked })).toBe(IceboxReason.Blocked);
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Frozen })).toBe("frozen");
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Blocked, blocked })).toBe("blocked on api (app:feat/api #7)");
  });
});
