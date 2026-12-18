import { describe, expect, test } from "bun:test";
import { daySpans, parseClock, windowProgress, Weekday, type WorkingHours, workingSeconds, workingTimeText } from "../src/working-hours";
import { FIVE_HOUR_SECS, limitColor, limitRows, timeLeft, WEEK_SECS } from "../src/limits";
import { limitLines } from "../src/perf-usage";
import { emptySeries, limitsView } from "../src/usage-stats";
import { foldLimit } from "../src/usage-series";

const NINE_TO_FIVE: WorkingHours = { days: [Weekday.Mon, Weekday.Tue, Weekday.Wed, Weekday.Thu, Weekday.Fri], startMin: 9 * 60, endMin: 17 * 60, breaks: [{ startMin: 12 * 60, endMin: 13 * 60 }] };
const HOUR_MS = 3_600_000;
const local = (day: number, hour: number, minute = 0) => new Date(2026, 11, day, hour, minute).getTime();

describe("parseClock", () => {
  test("reads HH:MM from 00:00 to 24:00", () => {
    expect(parseClock("09:00")).toBe(540);
    expect(parseClock("9:30")).toBe(570);
    expect(parseClock("24:00")).toBe(1440);
    expect(parseClock("24:01")).toBeUndefined();
    expect(parseClock("12:60")).toBeUndefined();
    expect(parseClock("noon")).toBeUndefined();
  });
});

describe("workingSeconds", () => {
  test("takes the break out of the day", () => {
    expect(daySpans(NINE_TO_FIVE)).toEqual([
      { startMin: 540, endMin: 720 },
      { startMin: 780, endMin: 1020 },
    ]);
  });

  test("a whole Monday to Sunday week is 35 hours", () => {
    expect(workingSeconds(NINE_TO_FIVE, local(7, 0), local(14, 0))).toBe(35 * 3600);
  });

  test("counts only the overlap with a partial day and skips the weekend", () => {
    expect(workingSeconds(NINE_TO_FIVE, local(8, 11), local(8, 14))).toBe(2 * 3600);
    expect(workingSeconds(NINE_TO_FIVE, local(11, 16), local(14, 10))).toBe(2 * 3600);
    expect(workingSeconds(NINE_TO_FIVE, local(12, 0), local(14, 0))).toBe(0);
  });

  test("an empty or reversed range is zero", () => {
    expect(workingSeconds(NINE_TO_FIVE, local(8, 10), local(8, 10))).toBe(0);
    expect(workingSeconds(NINE_TO_FIVE, local(8, 12), local(8, 10))).toBe(0);
  });
});

describe("windowProgress", () => {
  const resetsAt = local(14, 9) / 1000;

  test("wall time without working hours", () => {
    expect(windowProgress(resetsAt, WEEK_SECS, resetsAt - 3600)).toEqual({ elapsedSecs: WEEK_SECS - 3600, leftSecs: 3600 });
  });

  test("working time with working hours", () => {
    const now = local(9, 15) / 1000;

    expect(windowProgress(resetsAt, WEEK_SECS, now, NINE_TO_FIVE)).toEqual({ elapsedSecs: 19 * 3600, leftSecs: 16 * 3600 });
  });
});

describe("weekly limit with working hours", () => {
  const resetsAt = local(14, 9) / 1000;
  const thursdayEvening = local(10, 18);

  test("the projection counts only working time", () => {
    const limit = { pct: 50, resetsAt };

    expect(limitColor(limit, WEEK_SECS, thursdayEvening / 1000)).toBe("red");
    expect(limitColor(limit, WEEK_SECS, thursdayEvening / 1000, NINE_TO_FIVE)).toBe("green");
  });

  test("the sidebar countdown shows working time left", () => {
    const sessionReset = thursdayEvening / 1000 + 2 * 3600;
    const rows = limitRows({ at: thursdayEvening, fiveHour: { pct: 10, resetsAt: sessionReset }, weekly: { pct: 50, resetsAt } }, 40, thursdayEvening, NINE_TO_FIVE);

    expect(rows[0]).toContain(`10% ${timeLeft(2 * 3600)}`);
    expect(rows[1]).toContain("50% 7h0m");
    expect(workingTimeText(31.5 * 3600)).toBe("31h30m");
  });

  test("the burn is per working hour and the limit lands at the reset", () => {
    const s = foldLimit([{ kind: "limit-sample", at: thursdayEvening, weekly: { pct: 80, resetsAt } }], "weekly", 0, thursdayEvening, { maxGapMs: HOUR_MS, workingHours: NINE_TO_FIVE })!;

    expect(s.burnPerHour).toBeCloseTo(80 / 28, 2);
    expect(s.projectedPct).toBe(100);
    expect(s.hoursToLimit).toBe(7);
    expect(s.hitsLimit).toBe(false);
  });

  test("the five-hour window keeps wall time", () => {
    const sessionReset = thursdayEvening / 1000 + 2 * 3600;
    const sample = { kind: "limit-sample" as const, at: thursdayEvening, fiveHour: { pct: 60, resetsAt: sessionReset } };
    const wall = foldLimit([sample], "fiveHour", 0, thursdayEvening, { maxGapMs: HOUR_MS })!;
    const working = foldLimit([sample], "fiveHour", 0, thursdayEvening, { maxGapMs: HOUR_MS, workingHours: NINE_TO_FIVE })!;

    expect(working).toEqual(wall);
    expect(wall.burnPerHour).toBe(20);
    expect(limitColor(sample.fiveHour, FIVE_HOUR_SECS, thursdayEvening / 1000)).toBe("red");
  });

  test("the projection starts once a tenth of the working week has passed", () => {
    const mondayReset = local(14, 9) / 1000;
    const sample = (at: number) => ({ kind: "limit-sample" as const, at, weekly: { pct: 20, resetsAt: mondayReset } });
    const tenth = local(7, 13, 30);

    expect(foldLimit([sample(tenth)], "weekly", 0, tenth, { maxGapMs: HOUR_MS, workingHours: NINE_TO_FIVE })!.burnPerHour).toBeCloseTo(20 / 3.5, 2);
    expect(foldLimit([sample(tenth - 60_000)], "weekly", 0, tenth - 60_000, { maxGapMs: HOUR_MS, workingHours: NINE_TO_FIVE })!.burnPerHour).toBeUndefined();
    expect(limitColor({ pct: 20, resetsAt: mondayReset }, WEEK_SECS, tenth / 1000, NINE_TO_FIVE)).toBe("red");
    expect(limitColor({ pct: 20, resetsAt: mondayReset }, WEEK_SECS, (tenth - 60_000) / 1000, NINE_TO_FIVE)).toBe("green");
  });

  test("the Stats lines count the weekly countdown and the limit in working time", () => {
    const series = { ...emptySeries(), limits: [{ kind: "limit-sample" as const, at: thursdayEvening, fiveHour: { pct: 10, resetsAt: thursdayEvening / 1000 + 2 * 3600 }, weekly: { pct: 90, resetsAt } }] };
    const [session, sessionNow, weekly, weeklyNow] = limitLines(limitsView(series, 0, thursdayEvening, HOUR_MS, NINE_TO_FIVE), 20, thursdayEvening);

    expect(session).toContain("session");
    expect(sessionNow).not.toContain("working");
    expect(weekly).toContain("weekly");
    expect(weeklyNow).toContain("resets in 7h0m working");
    expect(weeklyNow).toContain("limit in 3h6m working (before the reset)");
  });
});
