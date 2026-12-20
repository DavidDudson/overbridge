import { describe, expect, test } from "bun:test";
import { tmuxConf } from "../src/tmux-layout";

describe("tmuxConf include", () => {
  test("is sourced quietly, quoted, after every line overbridge writes, then base-index is set back to 0", () => {
    expect(tmuxConf(["ob"], undefined, "/home/u/my tmux.conf")).toBe(`${tmuxConf(["ob"])}source-file -q "/home/u/my tmux.conf"\nset -g base-index 0\n`);
  });

  test("without one, the config has no include and no second base-index", () => {
    const conf = tmuxConf(["ob"]);

    expect(conf).not.toContain("source-file");
    expect(conf.match(/set -g base-index 0/g)).toHaveLength(1);
  });
});
