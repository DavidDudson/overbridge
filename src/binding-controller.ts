import { type BindingPane, isBindingKey } from "./binding-types";
import { bindingFor, bindingLegend, type BindingOutcome, type BindingTarget, type KeyBinding, keyOwner, paneBindings } from "./bindings";
import type { BindingSource } from "./bindings-run";
import { type Prompt, promptChunk, promptLine, PromptStepKind } from "./prompt";
import type { Input } from "./term";

/**
 * How a pane runs its key bindings: one owner, shared by the sidebar, the Tickets pane and the Pull Requests pane, of the
 * prompt a binding opens, the row it was opened on, the one run allowed at a time and the load fault. Pure over its
 * dependencies: the pane supplies its rows and draws what a step says, and `runBinding` does the I/O (and refuses an
 * empty answer to a prompt, after trimming it once).
 */

/** A row a binding can act on: an id that finds it again after the list moved, and how to build its target then. */
export interface BindingRow {
  id: string;
  target: () => BindingTarget;
}

export interface BindingControllerDeps {
  pane: BindingPane;
  source: Pick<BindingSource, "bindings" | "reload">;
  /** Carry out a binding; never rejects (`runBinding`). */
  run: (b: KeyBinding, target: BindingTarget, input: string | undefined) => Promise<BindingOutcome>;
  /** The row with `id` in the list the pane shows now, or undefined once it has left. */
  rowById: (id: string) => BindingRow | undefined;
  /** Called once a run has finished, with what it did. */
  settled: (outcome: BindingOutcome) => void;
  /** What a row is called in a footer: `ticket`, `PR`, `tab`. */
  noun: string;
}

/** What a key or an input chunk did, for the pane to show. */
export type BindingStep =
  /** Not a binding: the pane handles the key itself. */
  | { kind: "pass" }
  /** A footer line; `error` draws it as one. An empty message clears the footer (a cancelled prompt). */
  | { kind: "note"; message: string; error: boolean }
  /** The prompt opened or was edited; the pane draws `promptText()`. */
  | { kind: "prompt" }
  /** A run started; `settled` follows. */
  | { kind: "started"; label: string };

export interface BindingController {
  /** The bindings this pane takes, in config order. */
  bindings: () => KeyBinding[];
  /** The bindings as a legend fragment, `N note   T ticket sync`. */
  legend: () => string;
  /** The open prompt, if any. */
  prompt: () => Prompt | undefined;
  /** The open prompt as one footer line (question, text, cursor), or undefined. */
  promptText: () => string | undefined;
  /** Whether a run is going: a second one waits for it. */
  busy: () => boolean;
  /** A key the pane does not bind itself, with the selected row (none in an empty list). */
  press: (key: string, row: BindingRow | undefined) => BindingStep;
  /** The rest of an input chunk while the prompt is open: every input in it goes to the prompt. */
  feed: (inputs: readonly Input[]) => BindingStep;
  /** Re-read the block (the pane's refresh key); the load fault, if any, as one line. */
  reload: () => string | undefined;
}

export function createBindingController(deps: BindingControllerDeps): BindingController {
  let prompting: Prompt | undefined;
  let running: string | undefined;

  const bindings = () => paneBindings(deps.source.bindings(), deps.pane);
  const busyNote = (label: string): BindingStep => ({ kind: "note", message: `${label}: ${running ?? "a binding"} is still running, try again once it ends`, error: true });

  const start = (b: KeyBinding, row: BindingRow, input: string | undefined): BindingStep => {
    running = b.label;
    void deps.run(b, row.target(), input).then((outcome) => {
      running = undefined;
      deps.settled(outcome);
    });

    return { kind: "started", label: b.label };
  };

  const press = (key: string, row: BindingRow | undefined): BindingStep => {
    if (!isBindingKey(key) || keyOwner(deps.pane, key) !== undefined) {
      return { kind: "pass" };
    }

    // a key the pane does not bind may be a binding: the config is looked up again only then, never on a draw
    const fault = deps.source.reload();
    const b = bindingFor(bindings(), key);

    if (!b) {
      return fault ? { kind: "note", message: fault, error: true } : { kind: "pass" };
    }

    if (running !== undefined) {
      return busyNote(b.label);
    }

    if (!row) {
      return { kind: "note", message: `${b.label}: no ${deps.noun} selected`, error: true };
    }

    if (b.prompt !== undefined) {
      prompting = { text: "", binding: b.key, label: b.prompt, row: row.id };

      return { kind: "prompt" };
    }

    return start(b, row, undefined);
  };

  const feed = (inputs: readonly Input[]): BindingStep => {
    if (!prompting) {
      return { kind: "pass" };
    }

    const step = promptChunk(prompting, inputs);

    if (step.kind === PromptStepKind.Edit) {
      prompting = step.prompt;

      return { kind: "prompt" };
    }

    prompting = undefined;

    if (step.kind === PromptStepKind.Cancel) {
      return { kind: "note", message: "", error: false };
    }

    const { binding = "", row: id = "", text } = step.prompt;
    const b = bindingFor(bindings(), binding);

    if (!b) {
      return { kind: "note", message: `no binding on ${binding} any more`, error: true };
    }

    // the list may have moved while the user typed: act on the row the prompt was opened on, or on none
    const row = deps.rowById(id);

    if (!row) {
      return { kind: "note", message: `${b.label}: that ${deps.noun} left the list; not done`, error: true };
    }

    if (running !== undefined) {
      return busyNote(b.label);
    }

    return start(b, row, text);
  };

  return {
    bindings,
    legend: () => bindingLegend(bindings()),
    prompt: () => prompting,
    promptText: () => (prompting ? promptLine(`${prompting.label ?? prompting.binding}: `, prompting) : undefined),
    busy: () => running !== undefined,
    press,
    feed,
    reload: () => deps.source.reload(),
  };
}
