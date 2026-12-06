/**
 * The targeted diff panel: one edit's hunk, or one turn's change set, shown in the tab's diff column in place of its usual view.
 * A mod button runs `overbridge diff-panel toggle ...`, which writes `<meta>/diff-panel/<ws>.json`; `overbridge diff-viewer` polls it,
 * draws the panel while it is open, and closes it on Esc, a second click or after `PANEL_IDLE_MS` with no key. Nothing here writes the
 * diff-view or diff-focus files, so closing the panel leaves the main diff as it was.
 */
import { mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, numberField, parseJson, stringField } from "./json";

export type PanelTarget = { kind: "edit"; id: string; path: string; turnAt?: number } | { kind: "turn"; at: number };

export interface PanelOpen {
  open: true;
  target: PanelTarget;
  /** Bumps on every write, so the viewer sees a retarget of the same kind as new. */
  seq: number;
  /** The last key the viewer saw while the panel was open (ms); the idle close counts from it. */
  lastInputAt: number;
}

export interface PanelClosed {
  open: false;
  seq: number;
}

export type PanelState = PanelOpen | PanelClosed;

/** With no key for this long, the panel closes and the viewer follows the agent again. */
export const PANEL_IDLE_MS = 30_000;

export const CLOSED: PanelClosed = { open: false, seq: 0 };

export const panelPath = (meta: string, ws: string) => join(meta, "diff-panel", `${ws}.json`);

export const sameTarget = (a: PanelTarget, b: PanelTarget): boolean =>
  a.kind === "edit" ? b.kind === "edit" && a.id === b.id : b.kind === "turn" && a.at === b.at;

export type PanelEvent =
  | { kind: "toggle"; target: PanelTarget; now: number }
  | { kind: "close" }
  /** A key reached the viewer while the panel was open. */
  | { kind: "input"; now: number }
  /** Time passed with the panel open. */
  | { kind: "tick"; now: number };

/** The state after one event: a toggle on the open target closes it, on another target retargets; Esc and the idle timeout close. */
export function panelStep(state: PanelState, ev: PanelEvent): PanelState {
  const seq = state.seq + 1;

  switch (ev.kind) {
    case "toggle":
      return state.open && sameTarget(state.target, ev.target) ? { open: false, seq } : { open: true, target: ev.target, seq, lastInputAt: ev.now };
    case "close":
      return state.open ? { open: false, seq } : state;
    case "input":
      return state.open ? { ...state, lastInputAt: ev.now } : state;
    case "tick":
      return state.open && ev.now - state.lastInputAt >= PANEL_IDLE_MS ? { open: false, seq } : state;
  }
}

/** While the panel is open, an agent's edit does not move the viewer; the newest focus applies once it closes. */
export const holdsFocus = (state: PanelState): boolean => state.open;

export function parsePanel(text: string): PanelState {
  try {
    const raw = parseJson(text);

    if (!isJsonObject(raw)) return CLOSED;

    const seq = numberField(raw, "seq") ?? 0;

    if (raw.open !== true || !isJsonObject(raw.target)) return { open: false, seq };

    const target = raw.target;
    const lastInputAt = numberField(raw, "lastInputAt") ?? 0;

    if (target.kind === "edit") {
      const id = stringField(target, "id");
      const path = stringField(target, "path");

      if (!id || !path) return { open: false, seq };

      const turnAt = numberField(target, "turnAt");
      const edit: PanelTarget = turnAt === undefined ? { kind: "edit", id, path } : { kind: "edit", id, path, turnAt };

      return { open: true, seq, lastInputAt, target: edit };
    }

    const at = numberField(target, "at");

    return target.kind === "turn" && at !== undefined ? { open: true, seq, lastInputAt, target: { kind: "turn", at } } : { open: false, seq };
  } catch {
    return CLOSED;
  }
}

export function readPanel(meta: string, ws: string): PanelState {
  try {
    return parsePanel(readFileSync(panelPath(meta, ws), "utf8"));
  } catch {
    return CLOSED;
  }
}

const LOCK_WAIT_MS = 2_000;
const LOCK_STALE_MS = 5_000;

/** Runs `fn` holding an mkdir lock beside the panel file, so a button and the viewer's idle close never write over each other. */
function withLock<T>(lock: string, fn: () => T): T {
  const deadline = Date.now() + LOCK_WAIT_MS;
  let held = false;

  while (!held && Date.now() < deadline) {
    try {
      mkdirSync(lock);
      held = true;
    } catch {
      try {
        if (Date.now() - statSync(lock).mtimeMs > LOCK_STALE_MS) rmSync(lock, { recursive: true, force: true });
      } catch {
        // the holder released it meanwhile
      }

      Bun.sleepSync(10);
    }
  }

  if (!held) throw new Error(`diff-panel: ${lock} is held; try again`);

  try {
    return fn();
  } finally {
    rmSync(lock, { recursive: true, force: true });
  }
}

/** Applies `ev` to the stored state and writes the result; returns it. */
export function updatePanel(meta: string, ws: string, ev: PanelEvent): PanelState {
  const file = panelPath(meta, ws);

  mkdirSync(join(meta, "diff-panel"), { recursive: true });

  return withLock(`${file}.lock`, () => {
    const prev = readPanel(meta, ws);
    const next = panelStep(prev, ev);

    if (next === prev) return prev;

    const tmp = `${file}.${process.pid}.tmp`;

    try {
      writeFileSync(tmp, JSON.stringify(next));
      renameSync(tmp, file);
    } catch (e) {
      rmSync(tmp, { force: true });
      throw e;
    }

    return next;
  });
}
