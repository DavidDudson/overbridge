import { describe, expect, test } from "bun:test";
import { editorLink, webLink } from "../src/open-file";

describe("open-file links", () => {
  test("editor link is zed://file plus the absolute path", () => {
    expect(editorLink("/home/u/a b/c.ts")).toBe("zed://file/home/u/a%20b/c.ts");
  });

  test("web link points at the sha", () => {
    expect(webLink("o/r", "abc", "src/a (1).ts")).toBe("https://github.com/o/r/blob/abc/src/a%20(1).ts");
  });
});
