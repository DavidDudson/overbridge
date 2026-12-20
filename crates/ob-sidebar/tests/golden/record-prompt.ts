// Records tests/golden/prompt.json from the TypeScript prompt: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-prompt.ts`.
import { writeFileSync } from "node:fs";
import type { Input } from "../../../../src/term";
import { type Prompt, promptChunk } from "../../../../src/prompt";
import { next, pick } from "./record-entries";

const KEYS = ["a", "q", "7", " ", "é", "enter", "enter", "escape", "ctrl-c", "\x7f", "\b", "up", "tab", "😀"];
const input = (): Input => (next(8) === 0 ? { kind: "click", col: next(30), row: next(20) } : { kind: "key", key: pick(KEYS) });
const prompts: Prompt[] = [{ text: "" }, { text: "abc" }, { text: "ab " }, { text: "x", id: "ENG-1" }, { text: "z", binding: "n", label: "note", row: "t1" }];

const cases = Array.from({ length: 300 }, () => {
  const prompt = pick(prompts);
  const inputs = Array.from({ length: next(7) }, input);

  return { prompt, inputs, step: promptChunk(prompt, inputs) };
});

writeFileSync(new URL("./prompt.json", import.meta.url), `${JSON.stringify({ cases })}\n`);
