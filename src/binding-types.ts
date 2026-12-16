/**
 * The root config's `bindings` block, as `src/project-config.ts` parses it: per pane, a free key mapped to a command to
 * run or a text to type into an agent. No imports, so the config parser takes these without loading any pane code;
 * `src/bindings.ts` holds the logic over them.
 */

/** The panes a binding can live in: the tab sidebar, the Tickets tab (`@work`) and the Pull Requests tab (`@prs`). */
export const BINDING_PANES = ["sidebar", "tickets", "prs"] as const;

export type BindingPane = (typeof BINDING_PANES)[number];

/** The keys of one binding. */
export const BINDING_FIELDS = ["label", "run", "send", "prompt", "to"] as const;

/** One key's binding: a `label` for the legend and help, and exactly one of `run` (a `sh -c` command) or `send` (text typed into an agent). */
export interface Binding {
  label: string;
  run?: string;
  send?: string;
  /** Ask for one line of text first: it reaches `run` as `$OVERBRIDGE_INPUT` and is appended to `send`. */
  prompt?: string;
  /** `send` only: the orchestration tab (`@root`) to type into, instead of the row's own workspace. */
  to?: string;
}

/** Per pane, key to binding, in the order the config lists them. */
export type Bindings = Partial<Record<BindingPane, Record<string, Binding>>>;

/** A key a binding may take: one printable ASCII character, not a space. */
export const isBindingKey = (key: string): boolean => /^[!-~]$/.test(key);
