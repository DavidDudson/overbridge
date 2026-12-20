import { describe, expect, test } from "bun:test";
import { Severity, type RankedFinding } from "../src/review-types";
import { openChecklist, renderChecklist, ChecklistStep, stepChecklist, type Checklist } from "../src/review-checklist";
import type { Held } from "../src/review-held";
import { ReviewEvent } from "../src/review-post";

const f = (severity: Severity, file: string): RankedFinding => ({ severity, persona: "p", category: "c", file, line: 1, summary: `${file} problem`, detail: "d", suggestion: "" });
/** The held review for `findings` as `review hold` writes it: ids by position, everything but ideas for later kept. */

const hold = (findings: readonly RankedFinding[], ctx: { slug: string; pr: number; head: string; at: string; summary: string }): Held => ({
  ...ctx,
  findings: findings.map((x, id) => ({ id, severity: x.severity, persona: x.persona, file: x.file, line: x.line, summary: x.summary, detail: x.detail, suggestion: x.suggestion, keep: x.severity !== Severity.Future })),
});

const held = () => hold([f(Severity.ChangeRequested, "a.ts"), f(Severity.Nit, "b.ts"), f(Severity.Future, "c.ts")], { slug: "acme/app", pr: 7, head: "h", at: "t", summary: "Fine." });
const keys = (c: Checklist, ...ks: string[]) => ks.reduce((s, k) => stepChecklist(s, k).state, c);
const flags = (c: Checklist) => c.held.findings.map((x) => x.keep);

describe("checklist", () => {
  test("space toggles the selected finding and asks to save it", () => {
    const s = stepChecklist(keys(openChecklist("w", held()), "j"), " ");
    expect(flags(s.state)).toEqual([true, false, false]);
    expect(s.effect).toMatchObject({ kind: "save" });
  });

  test("a toggles all: all on first, then all off", () => {
    const all = keys(openChecklist("w", held()), "a");
    expect(flags(all)).toEqual([true, true, true]);
    expect(flags(keys(all, "a"))).toEqual([false, false, false]);
  });

  test("the cursor stays inside the list", () => {
    expect(keys(openChecklist("w", held()), "k", "k").selected).toBe(0);
    expect(keys(openChecklist("w", held()), "j", "j", "j", "j").selected).toBe(2);
    expect(keys(openChecklist("w", held()), "G").selected).toBe(2);
  });

  test("nothing is sent without the confirm step", () => {
    const list = openChecklist("w", held());
    expect(stepChecklist(list, "y").effect).toBeUndefined();
    const confirm = keys(list, "enter");
    expect(confirm.stage).toBe(ChecklistStep.Confirm);
    expect(stepChecklist(confirm, "y").effect).toEqual({ kind: "send", event: ReviewEvent.Comment, withComments: true });
  });

  test("c switches between comment and request changes before confirming", () => {
    expect(stepChecklist(keys(openChecklist("w", held()), "c", "enter"), "y").effect).toMatchObject({ event: ReviewEvent.RequestChanges });
  });

  test("esc at confirm returns to the list; esc at the list closes", () => {
    const confirm = keys(openChecklist("w", held()), "enter");
    expect(stepChecklist(confirm, "escape").state.stage).toBe(ChecklistStep.List);
    expect(stepChecklist(openChecklist("w", held()), "escape").effect).toEqual({ kind: "close" });
  });

  test("an approval opens at confirm, sends the summary only, and esc closes", () => {
    const a = openChecklist("w", held(), true);
    expect(a.stage).toBe(ChecklistStep.Confirm);
    expect(stepChecklist(a, "y").effect).toEqual({ kind: "send", event: ReviewEvent.Approve, withComments: false });
    expect(stepChecklist(a, "escape").effect).toEqual({ kind: "close" });
  });

  test("other keys at confirm do nothing", () => {
    const confirm = keys(openChecklist("w", held()), "enter");
    expect(stepChecklist(confirm, " ")).toEqual({ state: confirm });
  });

  test("renders to the requested size in both stages", () => {
    const list = openChecklist("w", held());

    for (const c of [list, keys(list, "enter"), openChecklist("w", { ...held(), findings: [] })]) {
      const rows = renderChecklist(c, 60, 14);
      expect(rows).toHaveLength(14);
    }

    expect(renderChecklist(list, 60, 14).join("\n")).toContain("2/3 will be sent");
  });
});
