import { describe, expect, test } from "bun:test";
import { DEFAULT_LINKS, fileLinkSection, fillLink, GITHUB_LINK, linkTemplateProblems } from "../src/file-links";
import { resolveCommitted } from "../src/config-read";
import { ideFromEnv, IdeName } from "../src/ide";

const ideOf = (yaml: string) => resolveCommitted(yaml, undefined, "f.yml").ide;

describe("linkTemplateProblems", () => {
  test("every default and the GitHub link are valid", () => {
    for (const link of [...Object.values(DEFAULT_LINKS).filter((l) => l !== undefined), GITHUB_LINK]) {
      expect(linkTemplateProblems(link)).toEqual([]);
    }
  });

  test("an unknown placeholder and a link with no file are reported", () => {
    expect(linkTemplateProblems("x://{file}:{line}")).toEqual([
      "unknown placeholder {file} (allowed: {path}, {line}, {relpath}, {owner}, {repo}, {sha})",
      "needs {path} or {relpath}, so the link names a file",
    ]);
    expect(linkTemplateProblems("x://{relpath}")).toEqual([]);
  });
});

describe("fillLink", () => {
  test("fills the placeholders it is given and keeps the rest", () => {
    expect(fillLink(GITHUB_LINK, { owner: "o", repo: "r", relpath: "a/b.ts", line: "3" })).toBe("https://github.com/o/r/blob/{sha}/a/b.ts#L3");
  });
});

describe("fileLinkSection", () => {
  test("zed with GitHub: the editor link, then the arrow to the permalink", () => {
    const section = fileLinkSection(ideOf("ide: zed\n"));
    expect(section).toContain("## File references");
    expect(section).toContain("[AGENTS.md:268](zed://file/abs/path/to/repo/AGENTS.md:268) [↗](https://github.com/<owner>/<repo>/blob/<sha>/AGENTS.md#L268)");
    expect(section).toContain("absolute path");
    expect(section).toContain("git rev-parse HEAD");
    expect(section).toContain("#L<start>-L<end>");
    expect(section).toContain("<file>:<start>-<end>");
  });

  test("github: false leaves the arrow and the GitHub steps out", () => {
    const section = fileLinkSection(ideOf("ide: { name: vscode, github: false }\n"));
    expect(section).toContain("[AGENTS.md:268](vscode://file/abs/path/to/repo/AGENTS.md:268)\n");
    expect(section).not.toContain("↗");
    expect(section).not.toContain("git rev-parse");
  });

  test("none links to the GitHub permalink alone", () => {
    const section = fileLinkSection(ideOf("ide: none\n"));
    expect(section).toContain("[AGENTS.md:268](https://github.com/<owner>/<repo>/blob/<sha>/AGENTS.md#L268)\n");
    expect(section).toContain("git rev-parse HEAD");
    expect(section).not.toContain("↗");
  });

  test("no ide, or none with github: false, leaves the section out", () => {
    expect(fileLinkSection(undefined)).toBe("");
    expect(fileLinkSection(ideOf("ide: { name: none, github: false }\n"))).toBe("");
  });

  test("tells the agent to encode spaces and parentheses in a link target", () => {
    expect(fileLinkSection(ideOf("ide: zed\n"))).toContain("`%20`");
  });

  test("a custom link that uses the GitHub placeholders keeps the GitHub steps", () => {
    const section = fileLinkSection(ideOf('ide: { name: zed, link: "https://gh.example/{owner}/{repo}/{sha}/{relpath}#{line}", github: false }\n'));
    expect(section).toContain("git remote get-url origin");
  });
});

describe("ideFromEnv", () => {
  test("a known ide name, trimmed, or undefined", () => {
    expect(ideFromEnv(" zed ")).toBe(IdeName.Zed);
    expect(ideFromEnv("code -w")).toBeUndefined();
    expect(ideFromEnv(undefined)).toBeUndefined();
  });
});
