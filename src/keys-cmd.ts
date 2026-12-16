import { bindingLines } from "./bindings";
import { bindingSource } from "./bindings-run";
import { leaderKey } from "./config";
import { allBindings, PRESS_KEYS } from "./keys";
import { tmuxKey } from "./leader";

/** The `bindings` lines (none without a block), or why the root config could not be read when it has a block. */
function rootBindingLines(): string[] {
  const source = bindingSource();
  const fault = source.fault();

  return fault ? [fault] : bindingLines(source.bindings());
}

/** `overbridge keys`: the shared key table, the leader chord and the root config's `bindings`. The tmux bindings are generated with the session config. */
export function keysCommand(): string {
  const leader = leaderKey();
  const bindings = rootBindingLines();
  const table = allBindings().map(([action, keys]) => `  ${keys.map((k) => (k === " " ? "space" : k)).join(", ").padEnd(18)} ${action}`);

  return [
    "shared list keys:",
    ...table,
    "",
    leader ? `leader chord: ${tmuxKey(leader)}, then a top panel button key: ${PRESS_KEYS.join(" ")}` : "leader chord: off",
    "set `[keys] leader` in repos.toml to change it",
    ...(bindings.length ? ["", ...bindings] : []),
  ].join("\n");
}
