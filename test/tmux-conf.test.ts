import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { chooseLayout } from "../src/layout";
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

const lastLine = (conf: string) => conf.trimEnd().split("\n").at(-1);

describe("tmuxConf include", () => {
  test("is sourced quietly, quoted, after every line overbridge writes", () => {
    const conf = tmuxConf(["ob"], undefined, "/home/u/my tmux.conf");

    expect(lastLine(conf)).toBe('source-file -q "/home/u/my tmux.conf"');
    expect(conf.indexOf("source-file")).toBeGreaterThan(conf.indexOf("switch-client -T overbridge"));
  });

  test("without one, the config is exactly what it was", () => {
    expect(tmuxConf(["ob"])).not.toContain("source-file");
    expect(tmuxConf(["ob"], undefined, undefined)).toBe(tmuxConf(["ob"]));
  });
});

describe("tmux-conf in the root config.yml", () => {
  test("a root-relative path resolves against the root", () => {
    writeFileSync(join(tmp, "config.yml"), "version: 1\ntmux-conf: my.tmux.conf\n");

    // the root is read with its symlinks resolved (macOS's /var is /private/var)
    expect(lastLine(chooseLayout(["w1"], ["ob"], "s").conf)).toBe(`source-file -q "${join(realpathSync(tmp), "my.tmux.conf")}"`);
  });

  test("a ~/ path resolves against the home folder", () => {
    writeFileSync(join(tmp, "config.yml"), "version: 1\ntmux-conf: ~/.config/overbridge/tmux.conf\n");

    expect(lastLine(chooseLayout(["w1"], ["ob"], "s").conf)).toBe(`source-file -q "${join(homedir(), ".config/overbridge/tmux.conf")}"`);
  });

  test("unset, nothing is sourced", () => {
    writeFileSync(join(tmp, "config.yml"), "version: 1\n");

    expect(chooseLayout(["w1"], ["ob"], "s").conf).not.toContain("source-file");
  });

  test("a root config that does not load never stops the layout", () => {
    writeFileSync(join(tmp, "config.yml"), "version: 1\ntmux-conf: ''\n");
    const choice = chooseLayout(["w1"], ["ob"], "s");

    expect(choice.conf).not.toContain("source-file");
    expect(choice.conf).toContain("set -g prefix None");
  });
});
