import { requireAgent } from "./agent-verify";
import { thaw, thawDeps } from "./icebox";
import { defaultMux, type Mux } from "./mux";
import { switchTab } from "./sidebar";
import { isIceboxed, isRemoving, readState } from "./state";
import { requireTab, TabFocus } from "./tab";
import { fail, log } from "./util";

/** The prompt a caller passed, and the one a newly opened tab falls back to without it. */
type TabPrompt = { prompt?: string; defaultPrompt?: string };

/**
 * Bring `ws`'s tab to the front, since you asked for it, opening one with `prompt` (else `defaultPrompt`) when
 * it has none (an iceboxed workspace is thawed instead, its agent reading the handoff and then `prompt`). An open tab already has its agent, so only an explicit `prompt` is reported as not sent.
 */
export function showTab(ws: string, prompts: TabPrompt = {}, mux: Mux = defaultMux()) {
  const w = readState().workspaces[ws];

  if (w && isRemoving(w)) {
    fail(`${ws} is being removed, so it gets no tab; once it is gone its claims are free`);
  }

  if (isIceboxed(w)) {
    // an iceboxed workspace has no tab and its agent has a handoff to read, so asking for it thaws it
    thaw(ws, { prompt: prompts.prompt }, thawDeps(mux));

    return;
  }

  if (mux.inSession() && mux.tabs().includes(ws)) {
    switchTab(ws, mux);

    if (prompts.prompt) {
      log(`${ws} already has a tab; prompt not sent`);
    }

    return;
  }

  requireTab(ws, prompts.prompt ?? prompts.defaultPrompt, TabFocus.Foreground, mux);
  requireAgent(ws, mux, undefined, prompts.prompt ?? prompts.defaultPrompt);
}
