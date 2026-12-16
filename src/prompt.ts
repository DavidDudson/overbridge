import type { Input } from "./term";

/**
 * A one-line text prompt, shared by the panes that ask for text: the sidebar's new-workspace prompt and a key
 * binding's `prompt` in the sidebar, Tickets and Pull Requests panes. Pure: each pane draws it in its own footer.
 *
 * `text` is what the user has typed. `id` is set once the new-workspace prompt got an id alone and asks which repo it
 * belongs to. `binding` is the key whose binding asked for the text, `label` the question it asked, and `row` the row it
 * was asked on, so a list that moves while the user types never sends the text to another row.
 */
export interface Prompt {
  text: string;
  id?: string;
  binding?: string;
  label?: string;
  row?: string;
}

export const PromptStepKind = { Edit: "edit", Cancel: "cancel", Submit: "submit" } as const;

export type PromptStepKind = (typeof PromptStepKind)[keyof typeof PromptStepKind];

export type PromptStep =
  | { kind: typeof PromptStepKind.Edit; prompt: Prompt }
  | { kind: typeof PromptStepKind.Cancel }
  | { kind: typeof PromptStepKind.Submit; prompt: Prompt };

const isPrintable = (key: string) => [...key].length === 1 && key >= " " && key !== "\x7f";

/**
 * One input applied to the open prompt. Every key goes here while the prompt is open, so `q`, `j` and
 * digits are typed rather than acting as pane keys. Esc and Ctrl-C cancel; clicks and arrows do nothing.
 */
export function promptInput(p: Prompt, input: Input): PromptStep {
  if (input.kind !== "key") {
    return { kind: PromptStepKind.Edit, prompt: p };
  }

  if (input.key === "escape" || input.key === "ctrl-c") {
    return { kind: PromptStepKind.Cancel };
  }

  if (input.key === "enter") {
    return { kind: PromptStepKind.Submit, prompt: p };
  }

  if (input.key === "\x7f" || input.key === "\b") {
    return { kind: PromptStepKind.Edit, prompt: { ...p, text: [...p.text].slice(0, -1).join("") } };
  }

  if (isPrintable(input.key)) {
    return { kind: PromptStepKind.Edit, prompt: { ...p, text: p.text + input.key } };
  }

  return { kind: PromptStepKind.Edit, prompt: p };
}

/**
 * The rest of one input chunk (one terminal read) applied to the open prompt. A paste arrives as one chunk, and the
 * terminal turns its newlines into Enter, so an Enter with more keys after it in the same chunk joins the lines with a
 * space instead of submitting. Only an Enter that ends the chunk submits. A submit or a cancel consumes the whole chunk,
 * so the tail of a paste is never read as pane keys.
 */
export function promptChunk(p: Prompt, inputs: readonly Input[]): PromptStep {
  let current = p;

  for (const [i, input] of inputs.entries()) {
    if (input.kind === "key" && input.key === "enter") {
      const more = inputs.slice(i + 1).some((next) => !(next.kind === "key" && next.key === "enter"));

      if (!more) {
        return { kind: PromptStepKind.Submit, prompt: current };
      }

      // \r\n, or a blank line, is one join
      const joined = current.text === "" || current.text.endsWith(" ") ? undefined : promptInput(current, { kind: "key", key: " " });

      if (joined?.kind === PromptStepKind.Edit) current = joined.prompt;
      continue;
    }

    const step = promptInput(current, input);

    if (step.kind === PromptStepKind.Cancel) {
      return step;
    }

    if (step.kind === PromptStepKind.Edit) current = step.prompt;
  }

  return { kind: PromptStepKind.Edit, prompt: current };
}

/** The prompt as one footer line: its question, the typed text and a cursor. */
export const promptLine = (label: string, p: Prompt): string => `${label}${p.text}█`;
