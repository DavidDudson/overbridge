import { describe, expect, test } from "bun:test";
import { type BindingControllerDeps, type BindingRow, createBindingController } from "../src/binding-controller";
import type { Bindings } from "../src/binding-types";
import type { BindingOutcome, BindingTarget, KeyBinding } from "../src/bindings";
import { promptChunk, PromptStepKind } from "../src/prompt";
import { decodeInput, type Input } from "../src/term";

const BINDINGS: Bindings = {
  tickets: {
    T: { label: "sync", send: "/ticket-sync", to: "@root" },
    N: { label: "note", prompt: "Note", run: "my-notes" },
  },
};

const keysOf = (text: string): Input[] => decodeInput(text);

/** A controller over a list of tickets the test moves, with runs it settles by hand. */
function setup(over: Partial<BindingControllerDeps> = {}) {
  let rows = ["ENG-1", "ENG-2"];
  let fault: string | undefined;
  const runs: Array<{ b: KeyBinding; target: BindingTarget; input: string | undefined; done: (o: BindingOutcome) => void }> = [];
  const settled: BindingOutcome[] = [];
  const row = (id: string): BindingRow => ({ id, target: () => ({ item: id }) });

  const keys = createBindingController({
    pane: "tickets",
    source: { bindings: () => (fault ? undefined : BINDINGS), reload: () => fault },
    run: (b, target, input) => new Promise((done) => runs.push({ b, target, input, done })),
    rowById: (id) => (rows.includes(id) ? row(id) : undefined),
    settled: (o) => settled.push(o),
    noun: "ticket",
    ...over,
  });

  return {
    keys,
    runs,
    settled,
    row,
    setRows: (next: string[]) => {
      rows = next;
    },
    setFault: (next: string | undefined) => {
      fault = next;
    },
  };
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("createBindingController", () => {
  test("a key the pane uses, or one with no binding, passes back to the pane", () => {
    const { keys, row } = setup();
    expect(keys.press("x", row("ENG-1"))).toEqual({ kind: "pass" });
    expect(keys.press("Q", row("ENG-1"))).toEqual({ kind: "pass" });
    expect(keys.legend()).toBe("T sync   N note");
  });

  test("a binding runs on the selected row, and says so when there is none", async () => {
    const { keys, runs, settled, row } = setup();
    expect(keys.press("T", undefined)).toEqual({ kind: "note", message: "sync: no ticket selected", error: true });
    expect(keys.press("T", row("ENG-1"))).toEqual({ kind: "started", label: "sync" });
    expect(runs[0]?.target).toEqual({ item: "ENG-1" });
    runs[0]?.done({ ok: true, message: "sync: sent to @root" });
    await flush();
    expect(settled).toEqual([{ ok: true, message: "sync: sent to @root" }]);
    expect(keys.busy()).toBe(false);
  });

  test("one run at a time: a second press while one runs is answered, not started", async () => {
    const { keys, runs, row } = setup();
    keys.press("T", row("ENG-1"));
    expect(keys.busy()).toBe(true);
    expect(keys.press("T", row("ENG-2"))).toEqual({ kind: "note", message: "sync: sync is still running, try again once it ends", error: true });
    expect(keys.press("N", row("ENG-2"))).toEqual({ kind: "note", message: "note: sync is still running, try again once it ends", error: true });
    expect(runs).toHaveLength(1);
    runs[0]?.done({ ok: true, message: "done" });
    await flush();
    expect(keys.press("T", row("ENG-2"))).toEqual({ kind: "started", label: "sync" });
  });

  test("a prompt keeps the row it opened on, even when the list moved while the user typed", () => {
    const { keys, runs, row } = setup();
    expect(keys.press("N", row("ENG-2"))).toEqual({ kind: "prompt" });
    expect(keys.promptText()).toBe("Note: █");
    expect(keys.feed(keysOf("after NNI"))).toEqual({ kind: "prompt" });
    expect(keys.promptText()).toBe("Note: after NNI█");
    // a refresh re-ranks the list; the cursor's index now points at another ticket, the prompt does not
    expect(keys.feed(keysOf("\r"))).toEqual({ kind: "started", label: "note" });
    expect(runs[0]?.target).toEqual({ item: "ENG-2" });
    expect(runs[0]?.input).toBe("after NNI");
    expect(keys.prompt()).toBeUndefined();
  });

  test("a row that left the list while the prompt was open is not acted on", () => {
    const { keys, runs, row, setRows } = setup();
    keys.press("N", row("ENG-2"));
    keys.feed(keysOf("hi"));
    setRows(["ENG-1"]);
    expect(keys.feed(keysOf("\r"))).toEqual({ kind: "note", message: "note: that ticket left the list; not done", error: true });
    expect(runs).toEqual([]);
  });

  test("Esc cancels the prompt and clears the footer", () => {
    const { keys, runs, row } = setup();
    keys.press("N", row("ENG-1"));
    expect(keys.feed(keysOf("half\x1b"))).toEqual({ kind: "note", message: "", error: false });
    expect(keys.prompt()).toBeUndefined();
    expect(runs).toEqual([]);
  });

  test("a pasted line with newlines is one answer: its tail is never read as pane keys", () => {
    const { keys, runs, row } = setup();
    keys.press("N", row("ENG-1"));
    // the whole chunk goes to the prompt; the n that would start a ticket in Tickets stays text
    expect(keys.feed(keysOf("fix typo\rnow"))).toEqual({ kind: "prompt" });
    expect(keys.promptText()).toBe("Note: fix typo now█");
    expect(runs).toEqual([]);
  });

  test("a bindings block that would not load says so on a free key, and is quiet without one", () => {
    const { keys, setFault, row } = setup();
    setFault("bindings not loaded: config.yml:; bindings.tickets.T: unknown key 'lable'");
    expect(keys.press("T", row("ENG-1"))).toEqual({ kind: "note", message: "bindings not loaded: config.yml:; bindings.tickets.T: unknown key 'lable'", error: true });
    expect(keys.reload()).toBe("bindings not loaded: config.yml:; bindings.tickets.T: unknown key 'lable'");
    setFault(undefined);
    expect(keys.press("Z", row("ENG-1"))).toEqual({ kind: "pass" });
  });

  test("a binding removed while its prompt was open says so", () => {
    const { keys, row, setFault } = setup();
    keys.press("N", row("ENG-1"));
    keys.feed(keysOf("x"));
    setFault("gone");
    expect(keys.feed(keysOf("\r"))).toEqual({ kind: "note", message: "no binding on N any more", error: true });
  });
});

describe("promptChunk", () => {
  test("Enter at the end of a chunk submits; Enter with more after it joins the lines with a space", () => {
    expect(promptChunk({ text: "" }, keysOf("one\r"))).toEqual({ kind: PromptStepKind.Submit, prompt: { text: "one" } });
    expect(promptChunk({ text: "" }, keysOf("one\r\ntwo"))).toEqual({ kind: PromptStepKind.Edit, prompt: { text: "one two" } });
    expect(promptChunk({ text: "" }, keysOf("one\r\ntwo\r\n"))).toEqual({ kind: PromptStepKind.Submit, prompt: { text: "one two" } });
  });

  test("Esc anywhere in the chunk cancels and takes the rest", () => {
    const key = (k: string): Input => ({ kind: "key", key: k });

    expect(promptChunk({ text: "a" }, [key("b"), key("escape"), key("m"), key("y")])).toEqual({ kind: PromptStepKind.Cancel });
  });

  test("a chunk of typing edits; backspace takes the last character", () => {
    expect(promptChunk({ text: "ab" }, keysOf("c\x7f\x7fz"))).toEqual({ kind: PromptStepKind.Edit, prompt: { text: "az" } });
  });
});
