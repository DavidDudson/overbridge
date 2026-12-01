import { type Held, keptFindings, toggled } from "./review-held";
import { ReviewEvent } from "./review-post";
import { boxBottom, boxRow, boxTop, bold, colorize, dim, fit as fitRaw, inverse, stripControl, type Color } from "./term";
import { Severity } from "./review-aggregate";

/** Held text comes from an untrusted PR: no escape sequence may reach the terminal through it. */
const fit = (s: string, w: number): string => fitRaw(stripControl(s), w);

/**
 * The post checklist: the held findings, each toggled on or off, then a confirm step before anything is sent.
 * Pure: `stepChecklist` turns a key into the next state and, at most, one effect for the pane to run.
 */

export const ChecklistStep = { List: "list", Confirm: "confirm" } as const;

export type ChecklistStep = (typeof ChecklistStep)[keyof typeof ChecklistStep];

export interface Checklist {
  ws: string;
  held: Held;
  selected: number;
  stage: ChecklistStep;
  event: ReviewEvent;
}

export type Effect =
  | { kind: "save"; held: Held }
  | { kind: "send"; event: ReviewEvent; withComments: boolean }
  | { kind: "close" };

export interface Step {
  state: Checklist;
  effect?: Effect;
}

/** A checklist for `held`. `approve` opens straight at the confirm step: an approval sends the summary only. */
export const openChecklist = (ws: string, held: Held, approve = false): Checklist => ({ ws, held, selected: 0, stage: approve ? ChecklistStep.Confirm : ChecklistStep.List, event: approve ? ReviewEvent.Approve : ReviewEvent.Comment });

const last = (c: Checklist) => Math.max(0, c.held.findings.length - 1);

/** The next state for `key`. Toggling saves the held file; `y` at the confirm step sends. */
export function stepChecklist(c: Checklist, key: string): Step {
  if (c.stage === ChecklistStep.Confirm) {
    if (key === "y") return { state: c, effect: { kind: "send", event: c.event, withComments: c.event !== ReviewEvent.Approve } };

    if (key === "escape" || key === "n" || key === "q") {
      // an approval opened straight at confirm has no list to go back to
      return c.event === ReviewEvent.Approve ? { state: c, effect: { kind: "close" } } : { state: { ...c, stage: ChecklistStep.List } };
    }

    return { state: c };
  }

  switch (key) {
    case "j":
    case "down":
      return { state: { ...c, selected: Math.min(last(c), c.selected + 1) } };
    case "k":
    case "up":
      return { state: { ...c, selected: Math.max(0, c.selected - 1) } };
    case "g":
      return { state: { ...c, selected: 0 } };
    case "G":
      return { state: { ...c, selected: last(c) } };
    case " ": {
      const f = c.held.findings[c.selected];

      if (!f) return { state: c };
      const held = toggled(c.held, [f.id]);

      return { state: { ...c, held }, effect: { kind: "save", held } };
    }

    case "a": {
      const held = toggled(c.held, "all");

      return { state: { ...c, held }, effect: { kind: "save", held } };
    }

    case "c":
      return { state: { ...c, event: c.event === ReviewEvent.Comment ? ReviewEvent.RequestChanges : ReviewEvent.Comment } };
    case "enter":
      return { state: { ...c, stage: ChecklistStep.Confirm } };
    case "escape":
    case "q":
      return { state: c, effect: { kind: "close" } };
    default:
      return { state: c };
  }
}

const TIER: Record<Severity, { label: string; color: Color }> = {
  [Severity.ChangeRequested]: { label: "change", color: "red" },
  [Severity.Nit]: { label: "nit   ", color: "yellow" },
  [Severity.Future]: { label: "later ", color: "grey" },
};

const EVENT_WORD: Record<ReviewEvent, string> = { [ReviewEvent.Comment]: "comment", [ReviewEvent.RequestChanges]: "request changes", [ReviewEvent.Approve]: "approve" };

/** The overlay as `height` rows of `width` columns. */
export function renderChecklist(c: Checklist, width: number, height: number): string[] {
  const inner = width - 4;
  const kept = keptFindings(c.held).length;
  const total = c.held.findings.length;
  const title = `${c.held.slug}#${c.held.pr} · ${kept}/${total} will be sent`;
  const out = [boxTop(title, width)];
  const room = Math.max(1, height - 6);

  if (c.stage === ChecklistStep.Confirm) {
    const approve = c.event === ReviewEvent.Approve;
    const what = approve ? "the summary only (no line comments)" : `${kept} line comment(s) and the summary`;
    out.push(boxRow(bold(fit(`${EVENT_WORD[c.event]} ${c.held.slug}#${c.held.pr}`, inner))), boxRow(fit(`sends ${what}`, inner)), boxRow(dim(fit(c.held.summary || "(no summary)", inner))));

    while (out.length < height - 2) out.push(boxRow(fit("", inner)));
    out.push(boxRow(bold(fit("y send   esc cancel", inner))), boxBottom(width, "confirm", "yellow"));

    return out;
  }

  out.push(boxRow(dim(fit(c.held.summary || "(no summary)", inner))));
  const start = total <= room ? 0 : Math.min(total - room, Math.max(0, c.selected - Math.floor(room / 2)));

  for (let i = 0; i < room; i++) {
    const f = c.held.findings[start + i];

    if (!f) {
      out.push(boxRow(total === 0 && i === 0 ? dim(fit("no findings: the panel found nothing to hold", inner)) : fit("", inner)));
      continue;
    }

    const tier = TIER[f.severity];
    const plain = `[${f.keep ? "x" : " "}] ${tier.label} ${f.file}:${f.line} ${f.summary}`;
    const row = start + i === c.selected ? inverse(fit(plain, inner)) : fit(`[${f.keep ? "x" : " "}] `, 4) + colorize(tier.label, tier.color) + fit(` ${f.file}:${f.line} ${f.summary}`, inner - 4 - tier.label.length);
    out.push(boxRow(f.keep || start + i === c.selected ? row : dim(row)));
  }

  out.push(boxRow(dim(fit(`event: ${EVENT_WORD[c.event]}`, inner))), boxRow(bold(fit("␣ toggle   a all   c event   ⏎ review   esc close", inner))), boxBottom(width, total > room ? `${start + 1}-${Math.min(total, start + room)} of ${total}` : "held", "cyan"));

  while (out.length < height) out.splice(out.length - 1, 0, boxRow(fit("", inner)));

  return out;
}
