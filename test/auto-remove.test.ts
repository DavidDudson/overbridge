import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { REAP_MARKS_MAX_AGE_MS, readReapMarks } from "../src/auto-remove";

describe("reap marks", () => {
  const dir = mkdtempSync(join(tmpdir(), "reap-marks-"));
  const marks = { unsaved: new Set(["w2"]), faults: new Map([["w3", "boom"]]) };
  const publish = (at: number) => writeFileSync(join(dir, "reap.json"), JSON.stringify({ at, unsaved: ["w2"], faults: { w3: "boom" } }));

  test("two sidebars read the one result the tick published", () => {
    publish(1_000);
    expect(readReapMarks(dir, 1_000 + 10)).toEqual(marks);
    expect(readReapMarks(dir, 1_000 + 20)).toEqual(marks);
  });

  test("marks older than the limit, or unreadable, show nothing", () => {
    publish(1_000);
    expect(readReapMarks(dir, 1_000 + REAP_MARKS_MAX_AGE_MS + 1)).toEqual({ unsaved: new Set(), faults: new Map() });
    writeFileSync(join(dir, "reap.json"), "{nope");
    expect(readReapMarks(dir, 1_000)).toEqual({ unsaved: new Set(), faults: new Map() });
    rmSync(dir, { recursive: true, force: true });
    expect(readReapMarks(dir, 1_000)).toEqual({ unsaved: new Set(), faults: new Map() });
  });
});
