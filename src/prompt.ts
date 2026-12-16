import type { Input } from "./term";

/**
 * A one-line text prompt, shared by the panes that ask for text: the sidebar's new-workspace prompt and a key
 * binding's `prompt` in the sidebar, Tickets and Pull Requests panes. Pure: each pane draws it in its own footer.
 *
 * `text` is what the user has typed. `id` is set once the new-workspace prompt got an id alone and asks which repo it
 * belongs to. `binding` is the key whose binding asked for the text, and `label` the question it asked.
 */
export interface Prompt {
  text: string;
  id?: string;
  binding?: string;
  label?: string;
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

/** The prompt as one footer line: its question, the typed text and a cursor. */
export const promptLine = (label: string, p: Prompt): string => `${label}${p.text}█`;
