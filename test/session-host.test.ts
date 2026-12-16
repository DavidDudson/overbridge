import { describe, expect, test } from "bun:test";
import { parseFrames, probeExtra, splitAt } from "../src/session-host";

const frame = (tag: number, payload: string) => {
  const body = Buffer.from(payload);
  const head = Buffer.alloc(5);
  head[0] = tag;
  head.writeUInt32BE(body.length, 1);

  return Buffer.concat([head, body]);
};

describe("parseFrames", () => {
  test("reads whole frames and keeps a partial one for the next chunk", () => {
    const wire = Buffer.concat([frame(0, "hi"), frame(1, '{"code":3}'), frame(0, "partial")]);
    const first = parseFrames(wire.subarray(0, wire.length - 3));

    expect(first.frames.map((f) => [f.tag, f.payload.toString()])).toEqual([
      [0, "hi"],
      [1, '{"code":3}'],
    ]);

    const second = parseFrames(Buffer.concat([first.rest, wire.subarray(wire.length - 3)]));

    expect(second.frames.map((f) => [f.tag, f.payload.toString()])).toEqual([[0, "partial"]]);
    expect(second.rest.length).toBe(0);
  });

  test("an empty payload is a frame and four bytes are not", () => {
    expect(parseFrames(frame(0, "")).frames.length).toBe(1);
    expect(parseFrames(Buffer.from([0, 0, 0, 0])).frames).toEqual([]);
  });
});

describe("splitAt", () => {
  test("splits an argv around the marker", () => {
    expect(splitAt(["nix", "develop", "-c", "claude", "--name", "w", ...probeExtra, "--append-system-prompt", "p"])).toEqual({ head: ["nix", "develop", "-c", "claude", "--name", "w"], tail: ["--append-system-prompt", "p"] });
  });

  test("gives up when a wrapper swallowed the marker into one string", () => {
    expect(splitAt(["sh", "-c", `claude ${probeExtra[0]}`])).toBeUndefined();
  });
});
