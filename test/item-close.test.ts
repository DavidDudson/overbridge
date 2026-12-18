import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { closeItem, CloseMode, gapMarker, gapTitle, rerunCommand } from "../src/item-close";
import { runItem } from "../src/item";
import type { ProjectManagement } from "../src/project-config";
import { fakeProvider } from "./helpers/fake-provider";

const items = [
  { id: "10", title: "Epic", url: "u10" },
  { id: "12", title: "Item", url: "u12" },
];

const pm: ProjectManagement = { name: "github", project: "acme/app" };

describe("closeItem", () => {
  test("A: --done closes an open item", () => {
    const p = fakeProvider(items);
    const r = closeItem(p, { id: "12", mode: CloseMode.Done });
    expect(r).toMatchObject({ ok: true, closed: true, commented: false });
    expect(p.status("12")).toBe("done");
  });

  test("A: --partial leaves it open and comments", () => {
    const p = fakeProvider(items);
    const r = closeItem(p, { id: "12", mode: CloseMode.Partial });
    expect(r).toMatchObject({ ok: true, closed: false, commented: true });
    expect(p.status("12")).toBe("open");
    expect(p.comments.get("12")).toEqual(["Partly done."]);
  });

  test("B: files the gap under the item's parent, with a marker, and returns both urls", () => {
    const p = fakeProvider(items, "github", [], { "12": "10" });
    const r = closeItem(p, { id: "12", mode: CloseMode.Done, gap: "Handle the edge case\nmore detail" });
    expect(r).toMatchObject({ ok: true, url: "https://fake.test/items/12", gap: { url: expect.stringContaining("fake.test"), existed: false } });
    expect(p.created).toHaveLength(1);
    expect(p.created[0]).toMatchObject({ title: "Handle the edge case", parent: "10" });
    expect(p.created[0]!.body).toContain(gapMarker("12"));
  });

  test("B: an item with no parent files the gap with none", () => {
    const p = fakeProvider(items);
    closeItem(p, { id: "12", mode: CloseMode.Done, gap: "rest" });
    expect(p.created[0]!.parent).toBeUndefined();
  });

  test("partial comment links the gap", () => {
    const p = fakeProvider(items);
    const r = closeItem(p, { id: "12", mode: CloseMode.Partial, gap: "rest" });
    expect(r.ok && r.gap).toBeTruthy();
    expect(p.comments.get("12")![0]).toContain("The rest: https://fake.test/items/");
  });

  test("C: a rerun neither refiles the gap, recloses, nor repeats the comment", () => {
    const p = fakeProvider(items);
    closeItem(p, { id: "12", mode: CloseMode.Done, gap: "rest" });
    const again = closeItem(p, { id: "12", mode: CloseMode.Done, gap: "rest" });
    expect(again).toMatchObject({ ok: true, closed: false, gap: { existed: true } });
    expect(p.created).toHaveLength(1);

    const q = fakeProvider(items);
    closeItem(q, { id: "12", mode: CloseMode.Partial, gap: "rest" });
    expect(closeItem(q, { id: "12", mode: CloseMode.Partial, gap: "rest" })).toMatchObject({ ok: true, commented: false });
    expect(q.created).toHaveLength(1);
    expect(q.comments.get("12")).toHaveLength(1);
  });

});

describe("closeItem, failures and reruns", () => {
  test("D: a failed step reports step, done and the exact next command", () => {
    const p = fakeProvider(items);
    p.closeItem = () => {
      throw new Error("HTTP 403");
    };

    const r = closeItem(p, { id: "12", mode: CloseMode.Done, gap: "it's left" });

    expect(r).toEqual({ ok: false, step: "close", done: ["gap"], error: "HTTP 403", next: "overbridge item close 12 --done --gap 'it'\\''s left'" });

    // the rerun finishes the close and finds the gap already filed
    p.closeItem = fakeProvider(items).closeItem;
    expect(closeItem(p, { id: "12", mode: CloseMode.Done, gap: "it's left" })).toMatchObject({ ok: true, gap: { existed: true } });
  });

  test("D: a failed gap stops before anything else changes", () => {
    const p = fakeProvider(items);
    p.createItem = () => {
      throw new Error("boom");
    };

    const r = closeItem(p, { id: "12", mode: CloseMode.Done, gap: "x", gapViaStdin: true });

    expect(r).toEqual({ ok: false, step: "gap", done: [], error: "boom", next: "overbridge item close 12 --done --gap-file -" });
    expect(p.status("12")).toBe("open");
  });

  test("the gap marker is closed and normalised: item 12 never finds item 123's gap, # and case do not matter", () => {
    expect(gapMarker("12")).not.toContain(gapMarker("123").slice(0, -1) + "x");
    expect(gapMarker("#12")).toBe(gapMarker("12"));
    expect(gapMarker("eng-5")).toBe(gapMarker("ENG-5"));

    const p = fakeProvider([...items, { id: "123", title: "Other", url: "u123" }]);
    closeItem(p, { id: "123", mode: CloseMode.Done, gap: "other gap" });
    const r = closeItem(p, { id: "12", mode: CloseMode.Done, gap: "my gap" });

    expect(r).toMatchObject({ ok: true, gap: { existed: false } });
    expect(p.created).toHaveLength(2);
  });

  test("an unreadable parent stops the gap step instead of filing the gap with no parent", () => {
    const p = fakeProvider(items);
    p.parentOf = () => {
      throw new Error("reading failed");
    };

    const r = closeItem(p, { id: "12", mode: CloseMode.Done, gap: "rest" });

    expect(r).toMatchObject({ ok: false, step: "gap", error: "reading failed" });
    expect(p.created).toHaveLength(0);
    expect(p.status("12")).toBe("open");
  });

  test("rerunCommand with no gap, and gapTitle cuts long first lines", () => {
    expect(rerunCommand({ id: "ENG-1", mode: CloseMode.Partial })).toBe("overbridge item close ENG-1 --partial");
    expect(gapTitle("\n## Heading\nbody")).toBe("Heading");
    expect(gapTitle("x".repeat(100))).toHaveLength(80);
  });
});

describe("runItem close", () => {
  const branch = () => "";

  test("needs exactly one of --done and --partial, and one gap source", () => {
    const p = fakeProvider(items);
    expect(() => runItem(p, pm, ["close", "12"], branch)).toThrow("exactly one");
    expect(() => runItem(p, pm, ["close", "12", "--done", "--partial"], branch)).toThrow("exactly one");
    expect(() => runItem(p, pm, ["close", "12", "--done", "--gap", "a", "--gap-file", "b"], branch)).toThrow("not both");
  });

  test("a blank gap is refused, and --gap-file reads the text from a file", () => {
    const p = fakeProvider(items);

    expect(() => runItem(p, pm, ["close", "12", "--done", "--gap", "  "], branch)).toThrow("gap is empty");

    const file = join(mkdtempSync(join(tmpdir(), "item-close-")), "gap.md");
    writeFileSync(file, "# From a file\nmore");
    runItem(p, pm, ["close", "12", "--done", "--gap-file", file], branch);

    expect(p.created[0]!.title).toBe("From a file");
  });

  test("prints compact JSON on success and throws the failure JSON otherwise", () => {
    const p = fakeProvider(items);

    expect(JSON.parse(runItem(p, pm, ["close", "12", "--done", "--gap", "rest"], branch)!)).toMatchObject({ ok: true, closed: true });

    expect(() => runItem(fakeProviderFailing(), pm, ["close", "12", "--done"], branch)).toThrow('"ok":false');
  });
});

function fakeProviderFailing() {
  const p = fakeProvider(items);
  p.closeItem = () => {
    throw new Error("no");
  };

  return p;
}
