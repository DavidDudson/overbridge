import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { awaitsGoAhead, endedOnQuestion, endsWithQuestion, lastAssistantText, readTail } from "../src/ask-rule";

const assistant = (...content: object[]) => JSON.stringify({ type: "assistant", message: { role: "assistant", content } });
const text = (t: string) => ({ type: "text", text: t });
const toolUse = (name: string) => ({ type: "tool_use", id: "t1", name, input: {} });
const user = (t: string) => JSON.stringify({ type: "user", message: { role: "user", content: t } });
const transcript = (...lines: string[]) => lines.join("\n") + "\n";

describe("endsWithQuestion", () => {
  test("a last paragraph ending in a question mark asks", () => {
    expect(endsWithQuestion("Tests pass.\n\nWant me to open the PR?")).toBe(true);
    expect(endsWithQuestion("Done.\n\n**Ship it now?**")).toBe(true);
    expect(endsWithQuestion("Two options:\n- A\n- B\n\nWhich one (A or B)?\nA is simpler.")).toBe(true);
  });

  test("a question earlier in the message, or a statement at the end, does not", () => {
    expect(endsWithQuestion("Why did it fail? The lock was stale.\n\nFixed and pushed.")).toBe(false);
    expect(endsWithQuestion("Opened the PR.")).toBe(false);
    expect(endsWithQuestion("")).toBe(false);
  });

  test("question marks in code are not questions", () => {
    expect(endsWithQuestion("Use `a?.b ?? c?` here.")).toBe(false);
    expect(endsWithQuestion("Pattern:\n\n```ts\nconst x = y ? 1 : 2; // why?\n```")).toBe(false);
  });
});

describe("awaitsGoAhead", () => {
  test("offers and waits with no question mark count", () => {
    for (const t of [
      "All green.\n\nReady to ship once you approve.",
      "Let me know if you want me to open the PR.",
      "I can ship this if you'd like.",
      "Say the word and I'll push.",
      "Awaiting your approval before I push.",
      "Waiting on your go-ahead.",
      "Tests pass. Ready to push on your go-ahead.",
      "Once you confirm, I'll merge.",
      "Let me know whether to squash.",
      "**Ready to ship** pending your approval.",
      "If you’d like, I can push this now.",
      "Ready for your approval.",
      "Waiting for your go-ahead to merge.",
      "Pushing with your approval.",
      "As soon as you confirm I merge.",
      "I can merge if you prefer.",
      "Let me know if you approve.",
      "Once you've approved, I'll push.",
      "Once you’re ready, I’ll push.",
      "I can push this\nif you'd like.",
      "Ready to merge pending your approval.",
    ]) {
      expect(awaitsGoAhead(t)).toBe(true);
    }
  });

  test("sign-offs, finished work and earlier paragraphs do not", () => {
    for (const t of [
      "Opened the PR and pushed.",
      "Done. Let me know if anything breaks.",
      "Fixed the bug.\n\nLet me know if you hit any issues.",
      "Ready to ship once you approve.\n\nPR opened and pushed; CI is left to the watch.",
      "Use `say the word` as the key.",
      "The helper is ready to use.",
      "The PR is open and ready for review.",
      "See the README if you want more detail.",
      "Follow-ups are your call.",
      "The branch is ready to merge once CI is green.",
      "Updated your call site.",
      "I fixed the bug; see the README if you want more detail.",
      "If you'd like more detail, see the summary I added to the README.",
      "Merged with your approval.",
      "No longer waiting for your approval; the PR is merged.",
      "Ready to merge once CI passes; you can follow progress in the PR.",
      "",
    ]) {
      expect(awaitsGoAhead(t)).toBe(false);
    }
  });

  test("a turn ending on such a statement ends on a question", () => {
    expect(endedOnQuestion(transcript(assistant(text("Ready to ship once you approve."))))).toBe(true);
    expect(endedOnQuestion(transcript(assistant(text("Ready to ship once you approve."), toolUse("AskUserQuestion"))))).toBe(false);
  });
});

describe("lastAssistantText", () => {
  test("reads the last assistant text block", () => {
    expect(lastAssistantText(transcript(user("hi"), assistant(text("first")), assistant(text("Ship it?"))))).toBe("Ship it?");
  });

  test("never reads back past the user's prompt into an earlier turn; a tool result is not a prompt", () => {
    const toolResult = JSON.stringify({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "t1", content: "ok" }] } });
    expect(lastAssistantText(transcript(assistant(text("Earlier question?")), user("go on")))).toBeUndefined();
    expect(lastAssistantText(transcript(user("go"), assistant(text("Now?")), toolResult))).toBe("Now?");
  });

  test("a turn that ended on a tool call has no text to judge", () => {
    expect(lastAssistantText(transcript(assistant(text("Asking."), toolUse("AskUserQuestion"))))).toBeUndefined();
  });

  test("skips lines that are not assistant messages or not JSON", () => {
    expect(lastAssistantText(transcript(assistant(text("Ready?")), "{not json", JSON.stringify({ type: "system" })))).toBe("Ready?");
    expect(lastAssistantText("")).toBeUndefined();
  });
});

describe("endedOnQuestion", () => {
  test("a plain-text question ends on a question; one asked with the tool does not", () => {
    expect(endedOnQuestion(transcript(assistant(text("Should I merge main first?"))))).toBe(true);
    expect(endedOnQuestion(transcript(assistant(toolUse("AskUserQuestion"))))).toBe(false);
  });
});

describe("readTail", () => {
  let dir: string;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "overbridge-ask-"));
  });

  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("keeps only whole lines from the newest bytes", () => {
    const file = join(dir, "t.jsonl");
    writeFileSync(file, "aaaa\nbbbb\ncccc\n");
    expect(readTail(file, 7)).toBe("cccc\n");
    expect(readTail(file, 1000)).toBe("aaaa\nbbbb\ncccc\n");
  });
});
