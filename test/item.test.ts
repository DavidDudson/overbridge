import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { runItem } from "../src/item";
import type { ProjectManagement } from "../src/project-config";
import { fakeProvider } from "./helpers/fake-provider";

const pm: ProjectManagement = { name: "github", project: "o/r", techDebt: "42" };
const items = [{ id: "12", title: "Add dark mode!", url: "https://fake.test/items/12" }];
const run = (p: ReturnType<typeof fakeProvider>, ...argv: string[]) => runItem(p, pm, argv);

describe("overbridge item", () => {
  test("create passes labels and parent through", () => {
    const p = fakeProvider();
    const out = JSON.parse(run(p, "create", "--title", "T", "--body", "B", "--label", "a", "--label", "b", "--parent", "5")!);
    expect(out.id).toBe("1000");
    expect(p.created[0]).toMatchObject({ title: "T", body: "B", labels: ["a", "b"], parent: "5" });
  });

  test("create --tech-debt files under the configured container", () => {
    const p = fakeProvider();
    run(p, "create", "--title", "T", "--body", "B", "--tech-debt");
    expect(p.created[0]!.parent).toBe("42");
  });

  test("create needs a title and a body", () => {
    expect(() => run(fakeProvider(), "create", "--body", "B")).toThrow("--title is required");
    expect(() => run(fakeProvider(), "create", "--title", "T")).toThrow("pass --body or --body-file");
  });

  test("edit replaces the body and prints nothing", () => {
    const p = fakeProvider(items);
    expect(run(p, "edit", "12", "--body", "new")).toBeUndefined();
    expect(p.bodies.get("12")).toBe("new");
  });

  test("create and edit read the body from --body-file", () => {
    const dir = mkdtempSync(join(tmpdir(), "item-body-"));
    const f = join(dir, "body.md");
    writeFileSync(f, "from a file");
    const p = fakeProvider(items);
    run(p, "create", "--title", "T", "--body-file", f);
    expect(p.created[0]!.body).toBe("from a file");
    run(p, "edit", "12", "--body-file", f);
    expect(p.bodies.get("12")).toBe("from a file");
    rmSync(dir, { recursive: true });
  });

  test("an unknown action prints the usage", () => {
    expect(() => run(fakeProvider(), "nope")).toThrow("usage: overbridge item");
  });
});
