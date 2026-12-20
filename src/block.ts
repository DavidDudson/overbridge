import { withState } from "./state";

/** Record that `ws`'s blocker went without merging, once. */
export const markBlockerGone = (ws: string, why: string): void =>
  withState((s) => {
    const w = s.workspaces[ws];
    const b = w?.iceboxed?.blocked;

    if (w?.iceboxed && b && !b.gone) w.iceboxed = { ...w.iceboxed, blocked: { ...b, gone: { at: new Date().toISOString(), why } } };
  });
