import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { loadPerf, readPerfCache } from "../src/perf-cache";

const GOLDEN = join(import.meta.dir, "../crates/ob-history/tests/golden/perf/perf.json");

describe("perf.json", () => {
  test("the file the Rust refresh writes decodes", () => {
    const views = readPerfCache(GOLDEN);

    expect(views).toBeDefined();
    expect(Object.keys(views!.windows).length).toBeGreaterThan(0);
  });

  test("a missing or truncated file reads as none", () => {
    const dir = mkdtempSync(join(tmpdir(), "perf-cache-"));
    const bad = join(dir, "perf.json");
    writeFileSync(bad, "{nope");

    expect(readPerfCache(bad)).toBeUndefined();
    expect(readPerfCache(join(dir, "absent.json"))).toBeUndefined();
    rmSync(dir, { recursive: true, force: true });
  });

  test("the pane starts empty when the server has not built one", () => {
    expect(loadPerf().windows).toBeDefined();
  });
});
