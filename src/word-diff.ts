/**
 * Word-level marks inside a changed line, pure: a removed line and the added line that replaced it are split into words and
 * the words they share are told from the words that changed, so a reader sees the two edited words and not two whole lines.
 */

export interface Seg {
  text: string;
  changed: boolean;
}

export interface WordPair {
  old: Seg[];
  new: Seg[];
}

/** Longer lines than this many words are shown whole: the comparison is quadratic. */
const MAX_WORDS = 300;

/** A pair sharing less than this part of its words is a different line, not an edit of one, and is shown whole. */
const MIN_SHARED = 0.4;

const ESC = "\x1b";
const RESET = `${ESC}[0m`;
const BOLD = `${ESC}[1m`;
const DIM = `${ESC}[2m`;

const isBlank = (t: string): boolean => /^\s+$/.test(t);

const tokens = (s: string): string[] => s.match(/\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]/gu) ?? [];

/** Marks the tokens outside `kept` as changed, merges neighbours, and folds a blank between two changes into them. */
function toSegs(toks: readonly string[], kept: ReadonlySet<number>): Seg[] {
  const marks = toks.map((text, i) => ({ text, changed: !kept.has(i) }));

  marks.forEach((m, i) => {
    if (!m.changed && isBlank(m.text) && marks[i - 1]?.changed && marks[i + 1]?.changed) m.changed = true;
  });

  const out: Seg[] = [];

  for (const m of marks) {
    const last = out[out.length - 1];

    if (last && last.changed === m.changed) last.text += m.text;
    else out.push({ ...m });
  }

  return out;
}

/** The words two versions of a line share and the words that changed; undefined when the lines are too long or too unlike to read as an edit. */
export function wordSegments(before: string, after: string): WordPair | undefined {
  const a = tokens(before);
  const b = tokens(after);

  if (a.length > MAX_WORDS || b.length > MAX_WORDS) return undefined;

  const table: number[][] = Array.from({ length: a.length + 1 }, () => Array.from({ length: b.length + 1 }, () => 0));

  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) table[i]![j] = a[i] === b[j] ? table[i + 1]![j + 1]! + 1 : Math.max(table[i + 1]![j]!, table[i]![j + 1]!);
  }

  const keptA = new Set<number>();
  const keptB = new Set<number>();
  let shared = 0;

  for (let i = 0, j = 0; i < a.length && j < b.length; ) {
    if (a[i] === b[j]) {
      keptA.add(i);
      keptB.add(j);

      if (!isBlank(a[i]!)) shared += a[i]!.length;
      i++;
      j++;
    } else if (table[i + 1]![j]! >= table[i]![j + 1]!) i++;
    else j++;
  }

  const size = (toks: readonly string[]) => toks.reduce((n, t) => n + (isBlank(t) ? 0 : t.length), 0);

  if (shared === 0 || shared < MIN_SHARED * Math.max(size(a), size(b))) return undefined;

  return { old: toSegs(a, keptA), new: toSegs(b, keptB) };
}

/** `segs` in colour `sgr` (an escape sequence): the changed words bold, the words around them dim. */
export const paintSegs = (segs: readonly Seg[], sgr: string): string => segs.map((s) => `${sgr}${s.changed ? BOLD : DIM}${s.text}${RESET}`).join("");
