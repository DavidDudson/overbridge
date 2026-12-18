import { describe, expect, test } from "bun:test";
import { runItem } from "../src/item";
import { fakeProvider } from "./helpers/fake-provider";

describe("overbridge item", () => {
  test("an unknown action prints the usage", () => {
    expect(() => runItem(fakeProvider(), ["nope"])).toThrow("usage: overbridge item");
  });
});
