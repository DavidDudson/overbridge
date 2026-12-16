import { BINDING_PANES, type Binding, type BindingPane, type Bindings } from "./binding-types";
import { TIMED_OUT_CODE } from "./bounded";
import { type Action, allBindings, Keyset, type LegendEntry } from "./keys";
import { ACTION_KEY, WATCH_KEY } from "./pr-stage";
import { ARTIFACTS_KEY, EXPAND_KEY, FOCUS_KEY, FREEZE_KEY, HELP_KEY, KILL_KEY, LAYOUT_KEY, NEW_KEY, NEXT_KEY, PERF_KEY, REVIEW_KEY, SORT_KEY } from "./sidebar-keys";
import { flatLine } from "./term";

/**
 * Key bindings from the root config's `bindings` block (`src/binding-types.ts`): what a pane does with a key it does not
 * bind itself. Pure: the panes load the block, `src/bindings-run.ts` runs a binding, and this module decides which
 * bindings a pane takes, what they are told and what the footer says after.
 */

/** One binding with its key, as a pane lists it. */
export interface KeyBinding extends Binding {
  key: string;
}

/** How a pane is named in a conflict message and the help panel. */
export const PANE_TITLE: Record<BindingPane, string> = { sidebar: "sidebar", tickets: "Tickets pane", prs: "Pull Requests pane" };

/** The sidebar's keys: its own constants (`src/sidebar-keys.ts`) and the moves `stepFor` and the help panel take. */
const SIDEBAR_KEYS: ReadonlyMap<string, string> = new Map([
  ["j", "next tab"],
  ["k", "previous tab"],
  ["h", "tab history back"],
  ["l", "tab history forward"],
  ["q", "quit"],
  [HELP_KEY, "help"],
  [NEXT_KEY, "next tab needing you"],
  [PERF_KEY, "the Stats tab"],
  [ARTIFACTS_KEY, "the artifacts viewer"],
  [REVIEW_KEY, "review proposals"],
  [FOCUS_KEY, "focus"],
  [LAYOUT_KEY, "compact / wide cards"],
  [FREEZE_KEY, "freeze"],
  [KILL_KEY, "kill"],
  [SORT_KEY, "sort order"],
  [NEW_KEY, "new workspace"],
  [EXPAND_KEY, "expand this card"],
]);

/** The one-character keys of the shared table (`src/keys.ts`) that `keysets` use, with their action. */
const sharedKeys = (...keysets: ReadonlyArray<readonly Action[]>): Array<[string, string]> =>
  allBindings().flatMap(([action, keys]) => (keysets.some((k) => k.includes(action)) ? keys.filter((k) => k.length === 1).map((k): [string, string] => [k, action]) : []));

/** The keys each pane already uses, with what they do: every view of its tab, so a binding never shadows one. */
const PANE_KEYS: Record<BindingPane, ReadonlyMap<string, string>> = {
  sidebar: SIDEBAR_KEYS,
  tickets: new Map(sharedKeys(Keyset.worklist, Keyset.worklistDetail, Keyset.frozen)),
  prs: new Map([...sharedKeys(Keyset.prs, Keyset.reviews), ...Object.values(ACTION_KEY).map((a): [string, string] => [a.key, a.word]), [WATCH_KEY.toggle, "pause / resume watch"], [WATCH_KEY.wake, "wake workspace"]]),
};

/** What already uses `key` in `pane`, or undefined when a binding may take it: a digit, or one of the pane's keys. */
export function keyOwner(pane: BindingPane, key: string): string | undefined {
  return /^[0-9]$/.test(key) ? "a number key" : PANE_KEYS[pane].get(key);
}

/** One line per binding whose key the pane already uses: `bindings.prs.m: 'm' is taken by merge in the Pull Requests pane`. */
export function bindingConflicts(bindings: Bindings | undefined): string[] {
  return BINDING_PANES.flatMap((pane) =>
    Object.keys(bindings?.[pane] ?? {}).flatMap((key) => {
      const owner = keyOwner(pane, key);

      return owner === undefined ? [] : [`bindings.${pane}.${key}: '${key}' is taken by ${owner} in the ${PANE_TITLE[pane]}`];
    }),
  );
}

/** The bindings `pane` takes: every one whose key it does not use itself, in config order. */
export function paneBindings(bindings: Bindings | undefined, pane: BindingPane): KeyBinding[] {
  return Object.entries(bindings?.[pane] ?? {}).flatMap(([key, b]) => (keyOwner(pane, key) === undefined ? [{ ...b, key }] : []));
}

/** The binding on `key`, if any. */
export const bindingFor = (list: readonly KeyBinding[], key: string): KeyBinding | undefined => list.find((b) => b.key === key);

/** The bindings as legend items: the key and its label. */
export const bindingEntries = (list: readonly KeyBinding[]): LegendEntry[] => list.map((b) => ({ key: b.key, word: b.label }));

/** The bindings as a legend fragment, `N note   T ticket sync`, or "" with none. */
export const bindingLegend = (list: readonly KeyBinding[]): string => bindingEntries(list).map((e) => `${e.key} ${e.word}`).join("   ");

/** What a binding acts on: the row the pane has selected, or the sidebar's own tab. Unset fields are left out of the env. */
export interface BindingTarget {
  /** The workspace or orchestration tab the row stands for: the sidebar's own tab, or the workspace holding a ticket or PR. */
  name?: string;
  item?: string;
  itemUrl?: string;
  /** The repo: a registered name in Tickets, `owner/name` in Pull Requests. */
  repo?: string;
  pr?: number;
  prUrl?: string;
}

/** The variables a `run` binding gets beyond `OVERBRIDGE_ROOT` and `OVERBRIDGE_SELF`. */
export function bindingEnv(target: BindingTarget, input?: string): Record<string, string> {
  const pairs: Array<[string, string | number | undefined]> = [
    ["OVERBRIDGE_NAME", target.name],
    ["OVERBRIDGE_ITEM", target.item],
    ["OVERBRIDGE_ITEM_URL", target.itemUrl],
    ["OVERBRIDGE_REPO", target.repo],
    ["OVERBRIDGE_PR", target.pr],
    ["OVERBRIDGE_PR_URL", target.prUrl],
    ["OVERBRIDGE_INPUT", input],
  ];

  return Object.fromEntries(pairs.flatMap(([k, v]) => (v === undefined || v === "" ? [] : [[k, String(v)]])));
}

/** The text a `send` binding types: its `send`, then the prompt's text after a space, on one line. */
export const sendTextOf = (b: Binding, input?: string): string => flatLine(input ? `${b.send ?? ""} ${input}` : (b.send ?? ""));

/** Where a `send` binding types: its `to`, else the tab the row stands for. */
export const sendTargetOf = (b: Binding, target: BindingTarget): string | undefined => b.to ?? target.name;

/** How long a `run` binding may take before it is stopped. */
export const BINDING_TIMEOUT_MS = 30_000;

/** What a binding did, for the pane's footer. */
export interface BindingOutcome {
  ok: boolean;
  message: string;
}

/** The footer after a `run`: `<label>: done`, a stop at the time limit, or the first line of its error. */
export function runOutcome(label: string, result: { code: number; stderr: string }, timeoutMs = BINDING_TIMEOUT_MS): BindingOutcome {
  if (result.code === 0) {
    return { ok: true, message: `${label}: done` };
  }

  if (result.code === TIMED_OUT_CODE) {
    return { ok: false, message: `${label}: stopped after ${Math.round(timeoutMs / 1000)} s` };
  }

  const first = result.stderr.split("\n").map((l) => l.trim()).find(Boolean);

  return { ok: false, message: `${label}: ${first ?? `exit code ${result.code}`}` };
}

/** A workspace's claimed branch, as `workspaceForItem` reads state. */
export interface ClaimedBranch {
  ws: string;
  repo: string;
  branch: string;
}

const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/**
 * Whether `branch` names item `id`, as the providers name branches: a GitHub number at the start or after `/` or `#`,
 * followed by `-` or the end (`12-title`, `feat/12-title`); any other id as a whole word (`feat/ENG-12-title`).
 */
export function branchNamesItem(branch: string, id: string): boolean {
  const pattern = /^\d+$/.test(id) ? `(?:^|[/#])${escapeRegex(id)}(?:-|$)` : `(?:^|[^A-Za-z0-9])${escapeRegex(id)}(?![0-9])`;

  return new RegExp(pattern, "i").test(branch);
}

/**
 * The workspace holding ticket `id`: one with a claimed branch naming it, in one of `repos` (a GitHub number names an
 * item of its own repo only; a key such as `ENG-12` names it in any repo).
 */
export function workspaceForItem(claims: readonly ClaimedBranch[], id: string, repos: readonly string[]): string | undefined {
  const anyRepo = !/^\d+$/.test(id);

  return claims.find((c) => (anyRepo || repos.includes(c.repo)) && branchNamesItem(c.branch, id))?.ws;
}

/** What a binding does, in one phrase: `run: <command>` or `send: <text> → <target>`, with its prompt when it asks one. */
const actionText = (b: Binding): string => {
  const what = b.run === undefined ? `send: ${b.send ?? ""}${b.to ? ` → ${b.to}` : ""}` : `run: ${b.run}`;

  return b.prompt === undefined ? what : `${what} (asks: ${b.prompt})`;
};

/** `overbridge keys`' lines for the `bindings` block: one per binding, a conflicting one marked as ignored. */
export function bindingLines(bindings: Bindings | undefined): string[] {
  const rows = BINDING_PANES.flatMap((pane) =>
    Object.entries(bindings?.[pane] ?? {}).map(([key, b]) => {
      const owner = keyOwner(pane, key);
      const head = `  ${pane.padEnd(8)} ${key}  ${b.label.padEnd(16)} `;

      return owner === undefined ? `${head}${actionText(b)}` : `${head}ignored: '${key}' is taken by ${owner}`;
    }),
  );

  return rows.length ? ["bindings (root config.yml):", ...rows] : ["bindings: none (add a `bindings` block to the root config.yml)"];
}
