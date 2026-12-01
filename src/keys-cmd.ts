import { leaderKey } from "./config";
import { allBindings, PRESS_KEYS } from "./keys";
import { tmuxKey } from "./leader";

/** `overbridge keys`: the shared key table and the leader chord. The tmux bindings are generated with the session config. */
export function keysCommand(): string {
  const leader = leaderKey();
  const table = allBindings().map(([action, keys]) => `  ${keys.map((k) => (k === " " ? "space" : k)).join(", ").padEnd(18)} ${action}`);

  return [
    "shared list keys:",
    ...table,
    "",
    leader ? `leader chord: ${tmuxKey(leader)}, then a top panel button key: ${PRESS_KEYS.join(" ")}` : "leader chord: off",
    "set `[keys] leader` in repos.toml to change it",
  ].join("\n");
}
