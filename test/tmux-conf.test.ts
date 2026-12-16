import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { chooseLayout, tmuxInclude } from "../src/layout";
import { tmuxConf } from "../src/tmux-layout";

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-tmux-conf-"));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterEach(() => {
  if (savedRoot === undefined) delete process.env.OVERBRIDGE_ROOT;
  else process.env.OVERBRIDGE_ROOT = savedRoot;
  rmSync(tmp, { recursive: true, force: true });
});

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

describe("tmuxInclude", () => {
  test("a root-relative path resolves against the root", () => {
    // the root is read with its symlinks resolved (macOS's /var is /private/var)
    expect(tmuxInclude("my.tmux.conf")).toBe(join(realpathSync(tmp), "my.tmux.conf"));
  });

  test("a ~/ path resolves against the home folder, and an absolute one stays", () => {
    expect(tmuxInclude("~/.config/overbridge/tmux.conf")).toBe(join(homedir(), ".config/overbridge/tmux.conf"));
    expect(tmuxInclude("/etc/ob.tmux.conf")).toBe("/etc/ob.tmux.conf");
  });

  test("unset stays unset", () => {
    expect(tmuxInclude(undefined)).toBeUndefined();
  });
});

describe("chooseLayout", () => {
  test("puts the include it is given at the end of the server config", () => {
    const conf = chooseLayout(["w1"], ["ob"], "s", "/x/tmux.conf").conf;

    expect(conf.trimEnd().split("\n").slice(-2)).toEqual(['source-file -q "/x/tmux.conf"', "set -g base-index 0"]);
  });

  test("without one, nothing is sourced", () => {
    expect(chooseLayout(["w1"], ["ob"], "s").conf).not.toContain("source-file");
  });
});
