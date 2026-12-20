import { describe, expect, test } from "bun:test";
import { Feed, resumeHeaders } from "../src/events-client";

const frame = (event: string, data: object, id?: number) => ({ event, data: JSON.stringify(data), id });
const changed = (key: string, seq: number) => frame("changed", { key, seq }, seq);

describe("event feed resume", () => {
  test("a snapshot reloads and the next change names its view", () => {
    const feed = new Feed();

    expect(feed.resumeId()).toBeUndefined();
    expect(feed.apply(frame("snapshot", { seq: 10, keys: { perf: 9 } }))).toEqual({ kind: "reload" });
    expect(feed.apply(changed("top:w1", 11))).toEqual({ kind: "changed", key: "top:w1" });
    expect(feed.resumeId()).toBe(11);
  });

  test("a change already seen is ignored", () => {
    const feed = new Feed();
    feed.apply(changed("a", 5));

    expect(feed.apply(changed("a", 5))).toBeUndefined();
    expect(feed.apply(changed("b", 4))).toBeUndefined();
    expect(feed.apply(changed("b", 6))).toEqual({ kind: "changed", key: "b" });
  });

  test("a resync lost before its snapshot resumes from nothing", () => {
    const feed = new Feed();
    feed.apply(changed("a", 5));

    expect(feed.apply(frame("resync", { seq: 90 }))).toBeUndefined();
    expect(feed.resumeId()).toBeUndefined();
    expect(feed.apply(frame("snapshot", { seq: 90, keys: {} }))).toEqual({ kind: "reload" });
    expect(feed.resumeId()).toBe(90);
  });

  test("the reconnect sends the last id only when it can resume", () => {
    const feed = new Feed();

    expect(resumeHeaders(feed, { accept: "x" })).toEqual({ accept: "x" });
    feed.apply(changed("a", 7));
    expect(resumeHeaders(feed, { accept: "x" })).toEqual({ accept: "x", "last-event-id": "7" });
  });

  test("two frontends on one stream each keep their own position", () => {
    const gui = new Feed();
    const tui = new Feed();
    const stream = [frame("snapshot", { seq: 1, keys: {} }), changed("worklist", 2), changed("perf", 3)];

    for (const f of stream) gui.apply(f);
    for (const f of stream.slice(0, 2)) tui.apply(f);

    expect([gui.resumeId(), tui.resumeId()]).toEqual([3, 2]);
    expect(tui.apply(changed("perf", 3))).toEqual({ kind: "changed", key: "perf" });
    expect(gui.apply(changed("perf", 3))).toBeUndefined();
  });

  test("a change without seq falls back to the frame id and drops a replay of it", () => {
    const feed = new Feed();

    expect(feed.apply({ event: "changed", data: '{"key":"a"}', id: 5 })).toEqual({ kind: "changed", key: "a" });
    expect(feed.apply({ event: "changed", data: '{"key":"a"}', id: 5 })).toBeUndefined();
    expect(feed.resumeId()).toBe(5);
    expect(feed.apply({ event: "changed", data: "{}" })).toBeUndefined();
  });

  test("garbage and unknown frames give nothing", () => {
    const feed = new Feed();

    expect(feed.apply({ event: "changed", data: "nope" })).toBeUndefined();
    expect(feed.apply(frame("future", {}))).toBeUndefined();
    expect(feed.apply(frame("snapshot", { seq: "x" }))).toBeUndefined();
    expect(feed.resumeId()).toBeUndefined();
  });
});
