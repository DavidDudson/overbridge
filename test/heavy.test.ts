import { describe, expect, test } from "bun:test";
import { isHeavy } from "../src/heavy";

describe("isHeavy", () => {
  test.each([
    "ngc -p tsconfig.app.json",
    "ng build web",
    "nx run web:build:production",
    "nx run-many -t build -p a,b",
    "nx affected -t test --base=origin/main",
    "bunx nx run identity:test --include=**/a.spec.ts",
    "bun --cwd=/w/app x nx run web:build",
    "tsc --noEmit -p tools/tsconfig.json",
    "pnpm build",
    "npm run test:unit",
    "bun test apps/api/src/a.test.ts",
    "env NX_DAEMON=false nx build web",
    "node ./node_modules/@angular/cli/bin/ng.js build",
    "direnv exec . nx run web:build",
  ])("%s is heavy", (cmd) => {
    expect(isHeavy(cmd)).toBe(true);
  });

  test.each(["nx graph --file=/tmp/g.json", "nx show projects", "oxlint libs/a", "git status", "tsc --version", "bun install", "just check"])("%s is light", (cmd) => {
    expect(isHeavy(cmd)).toBe(false);
  });

  test("takes the words of a check as a list", () => {
    expect(isHeavy(["nx", "run", "web:build"])).toBe(true);
    expect(isHeavy(["oxlint", "src"])).toBe(false);
    // one word holding a whole script keeps its boundaries
    expect(isHeavy(["sh", "-c", "exec tsc --noEmit -p tsconfig.json"])).toBe(true);
  });
});
