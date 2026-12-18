// Records session-host.json from the TypeScript (`bun crates/ob-life/tests/golden/record-session-host.ts` from the repo root, at a commit that still has
// src/session-host.ts): the attach frame parser and the marker split of the supervised argv, over the inputs below. Bytes are written as hex.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseFrames, probeExtra, splitAt } from "../../../../src/session-host";

const frame = (tag: number, payload: string) => {
  const body = Buffer.from(payload);
  const head = Buffer.alloc(5);
  head[0] = tag;
  head.writeUInt32BE(body.length, 1);

  return Buffer.concat([head, body]);
};

const streams: Record<string, Buffer> = {
  empty: Buffer.alloc(0),
  "one output": frame(0, "hi"),
  "output then exit": Buffer.concat([frame(0, "ab"), frame(1, '{"code":3,"signal":null}')]),
  "empty payload": frame(0, ""),
  "short head": Buffer.from([0, 0, 0]),
  "cut payload": frame(0, "hello").subarray(0, 8),
  "whole then cut": Buffer.concat([frame(0, "x"), frame(0, "second").subarray(0, 7)]),
  "unknown tag": frame(7, "z"),
};

const frames = Object.entries(streams).map(([name, bytes]) => {
  const parsed = parseFrames(bytes);

  return {
    name,
    input: bytes.toString("hex"),
    frames: parsed.frames.map((item) => ({ tag: item.tag, payload: item.payload.toString("hex") })),
    rest: parsed.rest.toString("hex"),
  };
});

const argvs: Record<string, string[]> = {
  "marker in the middle": ["claude", "--settings", "s", ...probeExtra, "--name", "w"],
  "marker first": [...probeExtra, "claude"],
  "marker last": ["claude", ...probeExtra],
  "no marker": ["bash", "-c", "claude"],
  empty: [],
};

const splits = Object.entries(argvs).map(([name, argv]) => ({ name, argv, split: splitAt(argv) ?? null }));

writeFileSync(join(import.meta.dir, "session-host.json"), JSON.stringify({ marker: probeExtra[0], frames, splits }, null, 2) + "\n");
