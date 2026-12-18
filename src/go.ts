import { focusClaude } from "./panes";
import { orchestrationTab } from "./orchestration";
import { entries, pinnedCount } from "./sidebar";
import { defaultMux, type Mux } from "./mux";
import { isIceboxed, isRemoving, tryReadState } from "./state";
import { OverbridgeError } from "./util";

export const GO_USAGE = "usage: overbridge go <n>|<name>|next|prev";

function pickNumbered(tabs: string[], n: number, pinned: number): { tab: string } | { error: string } {
  const numbered = tabs.length - pinned;
  const tab = n >= 1 && n <= numbered ? tabs[pinned + n - 1] : undefined;

  return tab === undefined ? { error: `no workspace ${n}: ${numbered} workspace${numbered === 1 ? "" : "s"}` } : { tab };
}

function pickCycle(tabs: string[], current: string | undefined, direction: "next" | "prev"): { tab: string } | { error: string } {
  const at = current === undefined ? -1 : tabs.indexOf(current);

  if (at < 0) return { error: "not on a tab" };

  if (tabs.length < 2) return { error: "only one tab" };

  return { tab: tabs[(at + (direction === "next" ? 1 : tabs.length - 1)) % tabs.length]! };
}

/**
 * Which tab `arg` asks for among `tabs` (the sidebar's order, so numbers match its digits): a 1-based workspace
 * number (the first `pinned` tabs are orchestration tabs, which have none), `next` or `prev` from `current`
 * (wrapping), or a name (`root` reaches `@root`). An error says why not.
 */
export function pickGo(tabs: string[], current: string | undefined, arg: string, pinned = 0): { tab: string } | { error: string } {
  if (/^\d+$/.test(arg)) return pickNumbered(tabs, Number(arg), pinned);

  if (arg === "next" || arg === "prev") return pickCycle(tabs, current, arg);

  if (tabs.includes(arg)) return { tab: arg };
  const orchestration = orchestrationTab(`@${arg}`)?.tab;

  if (orchestration !== undefined && tabs.includes(orchestration)) return { tab: orchestration };

  return { error: `no tab '${arg}'` };
}

/** Why a workspace named `arg` has no tab, and what opens it; empty when state holds no such workspace. */
export function tablessHint(arg: string, workspaces = tryReadState().state.workspaces): string {
  const w = workspaces[arg];

  if (!w) {
    return "";
  }

  if (isRemoving(w)) {
    return `: ${arg} is being removed`;
  }

  return isIceboxed(w) ? `: ${arg} is iceboxed; \`overbridge thaw ${arg}\` reopens it` : `: ${arg} has no tab; \`overbridge tab ${arg}\` opens it`;
}

/**
 * `overbridge go <n>|<name>|next|prev`: switch to the tab and focus its Claude pane. Reaches the session by name
 * when run outside it. The sidebar's history is not touched, like `overbridge next`.
 */
export function go(arg: string, mux: Mux = defaultMux()): string {
  const list = entries(mux.tabs());
  const picked = pickGo(list.map((e) => e.tab), mux.currentTab(), arg, pinnedCount(list));

  if ("error" in picked) throw new OverbridgeError(picked.error + tablessHint(arg));
  const r = mux.goToTab(picked.tab);

  if (!r.ok) throw new OverbridgeError(`could not switch to ${picked.tab}: ${r.error || "no session"}`.trim());
  focusClaude(picked.tab, mux);

  return `→ ${picked.tab}`;
}
