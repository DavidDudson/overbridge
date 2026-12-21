import { describe, expect, test } from "bun:test";
import { blockedLabel, IceboxReason, type WorkspaceBlocked, iceboxLabel, iceboxReason } from "../src/state";

const SINCE = "2026-01-01T00:00:00.000Z";
const blocked: WorkspaceBlocked = { on: { ws: "api", repo: "app", branch: "feat/api", pr: 7 } };

describe("blocker details", () => {
  test("labels say what it waits on, or that the blocker went", () => {
    expect(blockedLabel(blocked)).toBe("blocked on api (app:feat/api #7)");
    expect(blockedLabel({ ...blocked, gone: { at: SINCE, why: "x" } })).toBe("blocker api removed, not merged");
  });
  test("iceboxLabel names the reason; an older record with no reason reads as frozen or blocked", () => {
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Paused })).toBe("paused");
    expect(iceboxLabel({ since: SINCE })).toBe("frozen");
    expect(iceboxReason({ since: SINCE, blocked })).toBe(IceboxReason.Blocked);
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Frozen })).toBe("frozen");
    expect(iceboxLabel({ since: SINCE, reason: IceboxReason.Blocked, blocked })).toBe("blocked on api (app:feat/api #7)");
  });
});
