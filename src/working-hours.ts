export const Weekday = { Sun: "sun", Mon: "mon", Tue: "tue", Wed: "wed", Thu: "thu", Fri: "fri", Sat: "sat" } as const;

export type Weekday = (typeof Weekday)[keyof typeof Weekday];

export const WEEKDAYS: readonly Weekday[] = [Weekday.Sun, Weekday.Mon, Weekday.Tue, Weekday.Wed, Weekday.Thu, Weekday.Fri, Weekday.Sat];

export interface ClockSpan {
  startMin: number;
  endMin: number;
}

export interface WorkingHours {
  days: readonly Weekday[];
  startMin: number;
  endMin: number;
  breaks: readonly ClockSpan[];
}

const DAY_MS = 86_400_000;
const MINUTES_PER_DAY = 24 * 60;
const CLOCK_RE = /^(\d{1,2}):(\d{2})$/;

export function parseClock(text: string): number | undefined {
  const m = CLOCK_RE.exec(text.trim());

  if (!m) {
    return undefined;
  }

  const hours = Number(m[1]);
  const minutes = Number(m[2]);
  const total = hours * 60 + minutes;

  return minutes < 60 && total <= MINUTES_PER_DAY ? total : undefined;
}

const cut = (span: ClockSpan, gap: ClockSpan): ClockSpan[] =>
  [
    { startMin: span.startMin, endMin: Math.min(span.endMin, gap.startMin) },
    { startMin: Math.max(span.startMin, gap.endMin), endMin: span.endMin },
  ].filter((s) => s.endMin > s.startMin);

export function daySpans(hours: WorkingHours): ClockSpan[] {
  return hours.breaks.reduce<ClockSpan[]>((spans, gap) => spans.flatMap((s) => cut(s, gap)), [{ startMin: hours.startMin, endMin: hours.endMin }]);
}

export function workingSeconds(hours: WorkingHours, fromMs: number, toMs: number): number {
  if (toMs <= fromMs) {
    return 0;
  }

  const first = new Date(fromMs);
  // two extra days cover the partial first and last day and a 23- or 25-hour daylight-saving day
  const dayCount = Math.ceil((toMs - fromMs) / DAY_MS) + 2;
  const spans = daySpans(hours);

  const dayMs = Array.from({ length: dayCount }, (_, i) => new Date(first.getFullYear(), first.getMonth(), first.getDate() + i))
    .filter((day) => hours.days.includes(WEEKDAYS[day.getDay()]!))
    .flatMap((day) =>
      spans.map((s) => {
        const start = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, s.startMin).getTime();
        const end = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, s.endMin).getTime();

        return Math.max(0, Math.min(end, toMs) - Math.max(start, fromMs));
      }),
    );

  return dayMs.reduce((t, ms) => t + ms, 0) / 1000;
}

export interface WindowProgress {
  elapsedSecs: number;
  leftSecs: number;
}

export function windowProgress(resetsAtSecs: number, windowSecs: number, nowSecs: number, hours?: WorkingHours): WindowProgress {
  const startSecs = resetsAtSecs - windowSecs;
  const at = Math.min(resetsAtSecs, Math.max(startSecs, nowSecs));

  if (!hours) {
    return { elapsedSecs: at - startSecs, leftSecs: resetsAtSecs - at };
  }

  return { elapsedSecs: workingSeconds(hours, startSecs * 1000, at * 1000), leftSecs: workingSeconds(hours, at * 1000, resetsAtSecs * 1000) };
}

export function workingTimeText(secs: number): string {
  const s = Math.max(0, Math.floor(secs));

  return `${Math.floor(s / 3600)}h${Math.floor((s % 3600) / 60)}m`;
}
