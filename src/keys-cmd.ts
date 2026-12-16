import { bindingLines } from "./bindings";
import { leaderKey } from "./config";
import { allBindings, PRESS_KEYS } from "./keys";
import { tmuxKey } from "./leader";
import { loadRootLayers } from "./project-config";
import { errorMessage } from "./util";

/** The `bindings` lines, or why the root config could not be read. */
function rootBindingLines(): string[] {
  try {
    return bindingLines(loadRootLayers().bindings);
  } catch (e) {
    return [`bindings: not loaded: ${errorMessage(e)}`];
  }
}

/** `overbridge keys`: the shared key table, the leader chord and the root config's `bindings`. The tmux bindings are generated with the session config. */
export function keysCommand(): string {
  const leader = leaderKey();
  const table = allBindings().map(([action, keys]) => `  ${keys.map((k) => (k === " " ? "space" : k)).join(", ").padEnd(18)} ${action}`);

  return [
    "shared list keys:",
    ...table,
    "",
    leader ? `leader chord: ${tmuxKey(leader)}, then a top panel button key: ${PRESS_KEYS.join(" ")}` : "leader chord: off",
    "set `[keys] leader` in repos.toml to change it",
    "",
    ...rootBindingLines(),
  ].join("\n");
}
