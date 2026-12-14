import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { BAN_DEFAULT_SHARE, coverageLines, labelCounts, nativeToolsCommand, toolLines, toolsJson, toolsMarkdown } from "../src/native-tools-cmd";
import { STAYS_SHELL, TOOLS } from "../src/native-tools";

const history = JSON.stringify([
  { source: "bash", label: "overbridge check", count: 100 },
  { source: "bash", label: "overbridge shell", count: 50 },
  { source: "bash", label: "overbridge status", count: 80 },
  { source: "bash", label: "ws start", count: 10 },
  { source: "check", label: "overbridge status", count: 999 },
  { source: "bash", label: "overbridge relaunch", count: 5 },
  { source: "bash", label: "overbridge", count: 7 },
  { source: "bash", label: "gh pr", count: 500 },
]);

describe("labelCounts", () => {
  test("keeps Bash rows of overbridge and ws by subcommand", () => {
    expect(labelCounts(history)).toEqual({ check: 100, shell: 50, status: 80, start: 10, relaunch: 5 });
  });

  test("anything that is not a list of rows is empty", () => {
    expect(labelCounts("{}")).toEqual({});
    expect(labelCounts("[1,null]")).toEqual({});
  });
});

describe("report", () => {
  test("coverage is the share of movable calls, with the shell forms apart", () => {
    const lines = coverageLines(labelCounts(history));

    expect(lines[0]).toContain("94.7%");
    expect(lines[0]).toContain("150 more are check/shell");
    expect(lines[1]).toContain("the ban is the default");
    expect(lines[2]).toBe("not covered: relaunch 5");
    expect(BAN_DEFAULT_SHARE).toBe(0.9);
  });

  test("below the share it says to stay at nudge", () => {
    expect(coverageLines({ status: 1, relaunch: 9 })[1]).toContain("nudge");
  });

  test("ls lists every tool and the forms that stay Bash", () => {
    const lines = toolLines();

    expect(lines.some((l) => l.startsWith("mcp__overbridge__status"))).toBe(true);
    expect(lines.filter((l) => l.startsWith("(stays Bash)"))).toHaveLength(2);
  });
});

describe("command", () => {
  test("rejects anything else with the usage", () => {
    expect(() => nativeToolsCommand([], () => "[]")).toThrow("usage");
    expect(() => nativeToolsCommand(["coverage", "--hours", "0"], () => "[]")).toThrow("usage");
    expect(() => nativeToolsCommand(["ls", "x"], () => "[]")).toThrow("usage");
  });

  test("coverage asks history for the window, 30 days by default", () => {
    const asked: number[] = [];

    expect(nativeToolsCommand(["coverage"], (h) => (asked.push(h), "[]"))).toBe(0);
    expect(nativeToolsCommand(["coverage", "--hours", "24"], (h) => (asked.push(h), "[]"))).toBe(0);
    expect(asked).toEqual([720, 24]);
  });
});

describe("tools.md", () => {
  test("the workspace skill's table is the generated one: run overbridge native-tools md > plugin/skills/workspace/tools.md", async () => {
    expect(await Bun.file("plugin/skills/workspace/tools.md").text()).toBe(toolsMarkdown());
  });

  test("it names every tool once, with its scope", () => {
    const md = toolsMarkdown();

    expect(md).toContain("| `mcp__overbridge__send` | `overbridge send` | `workspace`, `text` | orchestrator |");
    expect(md).toContain("| `mcp__overbridge__checkout` | `overbridge checkout` | `?repo`, `ref` | workspace |");
    expect(md).toContain("- `overbridge check`:");
  });
});

describe("json", () => {
  test("proto/native-tools.json is what the CLI prints, so the Rust table is not stale", () => {
    expect(readFileSync(join(import.meta.dir, "..", "proto", "native-tools.json"), "utf8")).toBe(toolsJson());
  });

  test("holds every tool and every command that stays in Bash", () => {
    const table = JSON.parse(toolsJson());

    expect(table.tools.map((t: { tool: string }) => t.tool)).toEqual(TOOLS.map((t) => t.tool));
    expect(table.staysShell).toEqual(STAYS_SHELL);
  });
});
