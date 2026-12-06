import { describe, expect, test } from "bun:test";
import { teeStdout } from "../src/check-queue";
import { createNxScan, daemonOf, isNxCommand } from "../src/nx-output";

const scanOf = (chunks: string[], daemon?: boolean, at = [1_500]) => {
  let i = 0;
  const scan = createNxScan(1_000, daemon, () => at[Math.min(i++, at.length - 1)]!);

  chunks.forEach((c) => scan.feed(c));

  return scan.result();
};

describe("createNxScan", () => {
  test("counts tasks by cache note and reports the wait before the first task header", () => {
    const out = [
      "> nx run a:build  [local cache]",
      "> nx run b:build  [existing outputs match the cache, left as is]",
      "> nx run c:build",
      "> nx run d:build  [remote cache]",
      "> nx run e:test",
    ].join("\n");

    expect(scanOf([out + "\n"], false)).toEqual({ hit: 2, replay: 1, miss: 2, startupMs: 500, daemon: false });
  });

  test("joins a header split across chunks and strips colour", () => {
    expect(scanOf(["\x1b[2m> nx run a:bu", "ild  [local cache]\x1b[0m\n> nx run b:build"])).toEqual({ hit: 1, replay: 0, miss: 1, startupMs: 500 });
  });

  test("a note that names no cache counts as a run", () => {
    expect(scanOf(["> nx run a:build  [something else]\n"])).toEqual({ hit: 0, replay: 0, miss: 1, startupMs: 500 });
  });

  test("drop forgets the counts", () => {
    const scan = createNxScan(0, undefined, () => 1);

    scan.feed("> nx run a:build\n");
    scan.drop();

    expect(scan.result()).toBeUndefined();
  });

  test("ignores output with no task header, and a header-like line that is not one", () => {
    expect(scanOf(["vitest run\n", "echo > nx run a:b\n", "no nx run here\n"])).toBeUndefined();
  });
});

describe("isNxCommand", () => {
  test("matches nx bare or by path, not a word that merely contains it", () => {
    expect([isNxCommand("nx run-many -t lint -p a"), isNxCommand("node_modules/.bin/nx affected -t test"), isNxCommand("pnpm exec nx build"), isNxCommand("vitest run nx-thing.test.ts"), isNxCommand("tsc --noEmit"), isNxCommand("rg -n nx src"), isNxCommand("a && nx run b:test")]).toEqual([true, true, true, false, false, false, true]);
  });
});

describe("daemonOf", () => {
  test("reads NX_DAEMON and leaves anything else unknown", () => {
    expect([daemonOf("false"), daemonOf("true"), daemonOf(undefined), daemonOf("1")]).toEqual([false, true, undefined, undefined]);
  });
});

describe("teeStdout", () => {
  test("passes every byte through unchanged while the scan reads the headers, even when a line is split between chunks", async () => {
    const enc = new TextEncoder();
    const chunks = ["> nx run a:bu", "ild  [local cache]\nout\n> nx run b:build\n"];
    const stream = new ReadableStream<Uint8Array>({ start(c) { chunks.forEach((x) => c.enqueue(enc.encode(x))); c.close(); } });
    const written: string[] = [];
    const scan = createNxScan(0, undefined, () => 5);

    await teeStdout(stream, scan, (chunk) => written.push(new TextDecoder().decode(chunk)));

    expect(written.join("")).toBe(chunks.join(""));
    expect(scan.result()).toEqual({ hit: 1, replay: 0, miss: 1, startupMs: 5 });
  });

  test("a stream that breaks mid-read resolves and drops the counts; a failing write does not stop the read", async () => {
    const enc = new TextEncoder();
    const broken = new ReadableStream<Uint8Array>({ start(c) { c.enqueue(enc.encode("> nx run a:build\n")); c.error(new Error("boom")); } });
    const scan = createNxScan(0, undefined, () => 1);

    await teeStdout(broken, scan, () => undefined);
    expect(scan.result()).toBeUndefined();

    const ok = new ReadableStream<Uint8Array>({ start(c) { c.enqueue(enc.encode("> nx run a:build\n")); c.close(); } });
    const kept = createNxScan(0, undefined, () => 1);

    await teeStdout(ok, kept, () => { throw new Error("EPIPE"); });
    expect(kept.result()).toMatchObject({ miss: 1 });
  });
});
