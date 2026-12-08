import { describe, expect, test } from "bun:test";
import { classify, FailClass, gatesRegex, looksInfra, runIds, tailOf } from "../src/ci-checks";
import { CheckBucket, type CheckRow } from "../src/pr-checks";

const JOB = "https://github.com/o/r/actions/runs/11/job/22";
const row = (name: string, bucket: CheckBucket, link = `https://ci/${name}`): CheckRow => ({ name, state: bucket.toUpperCase(), bucket, link });

describe("classification", () => {
  test.each([
    ["Error: connect ETIMEDOUT 1.2.3.4:443", true],
    ["curl: (22) The requested URL returned error: 503", true],
    ["Unable to download tool from https://x", true],
    ["The runner has received a shutdown signal", true],
    ["expected 1 to equal 2\n  at foo.test.ts:3", false],
    ["error TS2322: Type 'string' is not assignable", false],
    ["", false],
  ])("%j infra=%p", (tail, infra) => {
    expect(looksInfra(tail)).toBe(infra);
  });

  test("a cancelled run is cancel whatever its log says", () => {
    expect(classify(row("b", CheckBucket.Cancel), "ETIMEDOUT")).toBe(FailClass.Cancel);
  });

  test("run and job ids come from an Actions link only", () => {
    expect(runIds(JOB)).toEqual({ run: "11", job: "22" });
    expect(runIds("https://github.com/o/r/actions/runs/11")).toEqual({ run: "11" });
    expect(runIds("https://policy.example/x")).toBeUndefined();
  });

  test("tailOf keeps the last lines", () => {
    expect(tailOf("a\nb\nc\nd", 2)).toBe("c\nd");
  });

  test("gates join into one case-insensitive regex; none is undefined", () => {
    const g = gatesRegex(["policy-bot", "^visual"]);
    expect(g?.test("Policy-Bot")).toBe(true);
    expect(g?.test("Visual review")).toBe(true);
    expect(g?.test("build")).toBe(false);
    expect(gatesRegex([])).toBeUndefined();
  });
});
