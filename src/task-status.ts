import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { isJsonObject, numberField, objectField, parseJson } from "./json";
import { metaDir } from "./paths";

/**
 * The phase before a PR exists. Nothing in git says whether the agent is planning, coding or reviewing, so its Claude
 * records it with `overbridge phase`; the progress bar (`src/progress.ts`) reads it.
 */

/** Phases before a PR exists, which only the agent knows. */
export const PHASES = ["plan", "implement", "mob-review"] as const;

export type Phase = (typeof PHASES)[number];

/** Layer `n` of a stack of `of` layers, 1-based. */
export interface Layer {
  n: number;
  of: number;
}

export interface PhaseRecord {
  phase: Phase;
  /** The stack layer being built, when the work is a stack. */
  layer?: Layer;
  at: number;
}

export const phasePath = (ws: string) => join(metaDir(), "phase", `${ws}.json`);

/** `2/3` → `{n: 2, of: 3}`; undefined for anything else. */
export function parseLayer(text: string): Layer | undefined {
  const m = /^(\d+)\/(\d+)$/.exec(text);

  if (!m) return undefined;

  return validLayer(Number(m[1]), Number(m[2]));
}

const validLayer = (n: number, of: number): Layer | undefined => (Number.isInteger(n) && Number.isInteger(of) && n >= 1 && n <= of ? { n, of } : undefined);

/** Record `ws`'s phase (atomic rename, so the sidebar never reads half a file). */
export function writePhase(ws: string, phase: Phase, layer?: Layer, now = Date.now()) {
  const file = phasePath(ws);
  mkdirSync(dirname(file), { recursive: true });
  const record: PhaseRecord = layer ? { phase, layer, at: now } : { phase, at: now };
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(record) + "\n");
  renameSync(tmp, file);
}

export const clearPhase = (ws: string) => rmSync(phasePath(ws), { force: true });

/** The recorded phase of `ws`, or undefined when there is none or the file is unreadable. */
export function readPhase(ws: string): PhaseRecord | undefined {
  try {
    const raw = parseJson(readFileSync(phasePath(ws), "utf8"));

    if (!isJsonObject(raw)) return undefined;
    const phase = PHASES.find((p) => p === raw.phase);

    if (!phase) return undefined;
    const rawLayer = objectField(raw, "layer");
    const n = rawLayer && numberField(rawLayer, "n");
    const of = rawLayer && numberField(rawLayer, "of");
    const layer = n !== undefined && of !== undefined ? validLayer(n, of) : undefined;
    const at = numberField(raw, "at") ?? 0;

    return layer ? { phase, layer, at } : { phase, at };
  } catch {
    return undefined;
  }
}
