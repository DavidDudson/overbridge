import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { exportArgs, ExportMode, type ExportStatus, newestMtime, readExportStatus, statusAfterFailure as failed, statusAfterSuccess as succeeded, writeExportStatus } from "../src/export-status";
import { createExporter, dueExport, type ExporterDeps } from "../src/server-export";

const MIN = 60_000;
const HOUR = 60 * MIN;
const intervals = { minIntervalMs: MIN, onlineIntervalMs: HOUR };
const T0 = 10 * HOUR;

const base = { now: T0, historyAt: 0, linksAt: 0, lastStartAt: T0 - 2 * MIN, lastEndAt: T0 - 2 * MIN + 3_000, onlineAt: T0 - 10 * MIN, ghPaused: false };

describe("dueExport", () => {
  test("nothing changed since the last export: none", () => {
    expect(dueExport({ ...base, historyAt: base.lastStartAt - 1 }, intervals)).toBeUndefined();
  });

  test("history newer than the last export's start: offline", () => {
    expect(dueExport({ ...base, historyAt: base.lastStartAt + 1 }, intervals)).toBe(ExportMode.Offline);
  });

  test("links written during the last export do not count; a snapshot after it does", () => {
    expect(dueExport({ ...base, linksAt: base.lastEndAt - 1 }, intervals)).toBeUndefined();
    expect(dueExport({ ...base, linksAt: base.lastEndAt + 1 }, intervals)).toBe(ExportMode.Offline);
  });

  test("within the minimum interval: none, whatever changed", () => {
    expect(dueExport({ ...base, lastStartAt: T0 - MIN + 1, historyAt: T0, onlineAt: 0 }, intervals)).toBeUndefined();
  });

  test("an hour since the last online export: online, even with no change", () => {
    expect(dueExport({ ...base, onlineAt: T0 - HOUR }, intervals)).toBe(ExportMode.Online);
  });

  test("gh paused: the online export waits and a change still exports offline", () => {
    expect(dueExport({ ...base, onlineAt: 0, ghPaused: true }, intervals)).toBeUndefined();
    expect(dueExport({ ...base, onlineAt: 0, ghPaused: true, historyAt: T0 }, intervals)).toBe(ExportMode.Offline);
  });

  test("no export yet: one runs", () => {
    expect(dueExport({ ...base, lastStartAt: 0, lastEndAt: 0, onlineAt: T0 }, intervals)).toBe(ExportMode.Offline);
  });
});

const status = (o: Partial<ExportStatus> = {}): ExportStatus => ({ v: 1, path: "/x.jsonl", mode: ExportMode.Offline, exportedAt: T0 - 2 * MIN, lines: 5, durationMs: 3_000, onlineAt: T0 - 10 * MIN, ...o });

const deps = (o: Partial<ExporterDeps> = {}): ExporterDeps => ({
  historyAt: () => 0,
  linksAt: () => 0,
  run: async () => ({ lines: 7 }),
  ghPaused: () => false,
  readStatus: () => status(),
  writeStatus: () => undefined,
  path: "/x.jsonl",
  now: () => T0,
  log: () => undefined,
  ...o,
});

describe("createExporter", () => {
  test("picks up where the status on disk left off: no change, no export", async () => {
    let runs = 0;
    const e = createExporter(deps({ run: async () => (runs++, { lines: 1 }) }), intervals);
    expect(await e.tick()).toBe(false);
    expect(runs).toBe(0);
  });

  test("a change exports offline and writes the status", async () => {
    const modes: ExportMode[] = [];
    const written: ExportStatus[] = [];
    const e = createExporter(deps({ historyAt: () => T0 - 1, run: async (m) => (modes.push(m), { lines: 9 }), writeStatus: (s) => void written.push(s) }), intervals);

    expect(await e.tick()).toBe(true);
    expect(modes).toEqual([ExportMode.Offline]);
    expect(written).toEqual([{ v: 1, path: "/x.jsonl", mode: ExportMode.Offline, exportedAt: T0, lines: 9, durationMs: 0, onlineAt: T0 - 10 * MIN }]);
    expect(e.stats()).toMatchObject({ runs: 1, running: false, lastAt: T0, lastMode: ExportMode.Offline });
  });

  test("the next tick waits out the interval even though history keeps changing", async () => {
    let now = T0;
    let runs = 0;
    const e = createExporter(deps({ now: () => now, historyAt: () => now, run: async () => (runs++, { lines: 1 }) }), intervals);

    await e.tick();
    now += MIN - 1;
    expect(await e.tick()).toBe(false);
    now += 1;
    expect(await e.tick()).toBe(true);
    expect(runs).toBe(2);
  });

  test("a failure keeps the last success in the status, says why, and waits out the interval", async () => {
    let now = T0;
    const written: ExportStatus[] = [];
    const logs: string[] = [];
    const e = createExporter(deps({ now: () => now, historyAt: () => now, run: async () => Promise.reject(new Error("disk full")), writeStatus: (s) => void written.push(s), log: (m) => void logs.push(m) }), intervals);

    expect(await e.tick()).toBe(true);
    expect(written[0]).toEqual({ ...status(), error: "disk full", failedAt: T0 });
    expect(e.stats().lastError).toBe("disk full");
    expect(logs[0]).toContain("disk full");
    now += 1_000;
    expect(await e.tick()).toBe(false);
  });

  test("a tick while an export runs is skipped, never stacked", async () => {
    let release = () => {};
    let runs = 0;
    const e = createExporter(deps({ historyAt: () => T0, run: () => (runs++, new Promise((r) => (release = () => r({ lines: 1 })))) }), intervals);

    const first = e.tick();
    expect(e.busy).toBe(true);
    expect(await e.tick()).toBe(false);
    release();
    await first;
    expect(e.busy).toBe(false);
    expect(runs).toBe(1);
  });
});

describe("createExporter, failures and baselines", () => {
  test("a failing online export waits out its interval, and offline exports still run", async () => {
    let now = T0;
    const modes: ExportMode[] = [];

    const run = async (m: ExportMode) => {
      modes.push(m);

      if (m === ExportMode.Online) {
        throw new Error("gh timed out");
      }

      return { lines: 1 };
    };

    const e = createExporter(deps({ now: () => now, historyAt: () => now, readStatus: () => status({ onlineAt: 0 }), run }), intervals);

    await e.tick();
    now += MIN;
    await e.tick();
    now += MIN;
    await e.tick();
    expect(modes).toEqual([ExportMode.Online, ExportMode.Offline, ExportMode.Offline]);
  });

  test("a newer status on disk, from an export by hand, is the baseline and is built on", async () => {
    let disk = status();
    let now = T0;
    const written: ExportStatus[] = [];
    const e = createExporter(deps({ now: () => now, historyAt: () => T0 + 10_000, readStatus: () => disk, writeStatus: (s) => void written.push(s) }), intervals);

    disk = status({ mode: ExportMode.Online, exportedAt: T0, onlineAt: T0 });
    now = T0 + 30_000;
    expect(await e.tick()).toBe(false);
    now = T0 + MIN;
    expect(await e.tick()).toBe(true);
    expect(written[0]).toMatchObject({ mode: ExportMode.Offline, exportedAt: T0 + MIN, onlineAt: T0 });
  });

  test("a success after a failure clears the error in the status and the counters", async () => {
    let now = T0;
    let fail = true;
    const written: ExportStatus[] = [];
    const e = createExporter(deps({ now: () => now, historyAt: () => now, run: async () => (fail ? Promise.reject(new Error("x")) : { lines: 2 }), writeStatus: (s) => void written.push(s) }), intervals);

    await e.tick();
    fail = false;
    now += MIN;
    await e.tick();
    expect(written.at(-1)?.error).toBeUndefined();
    expect(e.stats().lastError).toBeUndefined();
  });

  test("no status on disk: the first export reads gh", async () => {
    const modes: ExportMode[] = [];
    const e = createExporter(deps({ readStatus: () => undefined, run: async (m) => (modes.push(m), { lines: 1 }) }), intervals);
    await e.tick();
    expect(modes).toEqual([ExportMode.Online]);
  });
});

describe("exportArgs", () => {
  test("offline passes --offline; online passes nothing", () => {
    expect(exportArgs(ExportMode.Offline)).toEqual(["--offline"]);
    expect(exportArgs(ExportMode.Online)).toEqual([]);
  });
});

describe("export status file", () => {
  let dir = "";

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "ob-export-"));
  });

  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("round-trips, and a success clears an earlier error", () => {
    const file = join(dir, "export", "status.json");
    const bad = failed(undefined, { path: "/p", mode: ExportMode.Online, at: 5, error: "gh down" });
    writeExportStatus(bad, file);
    expect(readExportStatus(file)).toEqual(bad);

    const good = succeeded(readExportStatus(file), { path: "/p", mode: ExportMode.Offline, startedAt: 10, durationMs: 2, lines: 3 });
    writeExportStatus(good, file);
    expect(readExportStatus(file)).toEqual({ v: 1, path: "/p", mode: ExportMode.Offline, exportedAt: 10, lines: 3, durationMs: 2, onlineAt: 0 });
  });

  test("an online success moves onlineAt; an offline one keeps it", () => {
    const online = succeeded(undefined, { path: "/p", mode: ExportMode.Online, startedAt: 10, durationMs: 1, lines: 1 });
    expect(online.onlineAt).toBe(10);
    expect(succeeded(online, { path: "/p", mode: ExportMode.Offline, startedAt: 20, durationMs: 1, lines: 1 }).onlineAt).toBe(10);
  });

  test("a missing, unparsable or foreign file reads as none", () => {
    expect(readExportStatus(join(dir, "none.json"))).toBeUndefined();
    writeFileSync(join(dir, "bad.json"), "{");
    expect(readExportStatus(join(dir, "bad.json"))).toBeUndefined();
    writeFileSync(join(dir, "v2.json"), JSON.stringify({ v: 2, path: "/p", mode: "offline" }));
    expect(readExportStatus(join(dir, "v2.json"))).toBeUndefined();
  });

  test("newestMtime is the newest file's mtime, 0 for a missing dir", () => {
    writeFileSync(join(dir, "a"), "");
    writeFileSync(join(dir, "b"), "");
    utimesSync(join(dir, "a"), 1_000, 1_000);
    utimesSync(join(dir, "b"), 2_000, 2_000);
    expect(newestMtime(dir)).toBe(2_000_000);
    expect(newestMtime(join(dir, "missing"))).toBe(0);
  });
});
