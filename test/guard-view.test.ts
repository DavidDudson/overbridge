import { describe, expect, test } from "bun:test";
import { check, type HookInput } from "../src/guard";
import { backtickedData, cdTarget, pathView, shellView, stripHeredocs } from "../src/shell-view";

const ctx = { root: "/w", ws: "ws1", home: "/home/u" };
const bash = (command: string, cwd = "/w/ws1/app"): HookInput => ({ cwd, tool_name: "Bash", tool_input: { command } });
const allowed = (command: string, cwd?: string) => expect(check(bash(command, cwd), ctx)).toBeUndefined();
const blocked = (command: string, cwd?: string) => expect(check(bash(command, cwd), ctx)).toBeDefined();

describe("stripHeredocs", () => {
  test("removes a data body and keeps the terminator", () => {
    expect(stripHeredocs("cat > a.ts <<'EOF'\nimport x from '../x';\nEOF\nls")).toBe("cat > a.ts <<'EOF'\nEOF\nls");
  });

  test("keeps a body fed to a shell, since it runs", () => {
    expect(stripHeredocs("bash <<EOF\nls ../x\nEOF")).toContain("ls ../x");
    expect(stripHeredocs("nix develop -c sh <<'EOF'\nls ../x\nEOF")).toContain("ls ../x");
    expect(stripHeredocs("<<EOF\nls ../x\nEOF")).toContain("ls ../x");
  });

  test("keeps everything when the terminator is missing", () => {
    const cmd = "cat <<EOF\ncat ../../ws2/x";

    expect(stripHeredocs(cmd)).toBe(cmd);
  });

  test("ignores a << inside quotes and a here-string", () => {
    expect(stripHeredocs("echo '<<EOF'\nls ../x\nEOF")).toContain("ls ../x");
    expect(stripHeredocs("cat <<<hi\nls ../x")).toContain("ls ../x");
  });

  test("handles <<- tabs, two heredocs on one line and a heredoc inside a substitution", () => {
    expect(stripHeredocs("cat <<-EOF\n\t../a\n\tEOF\nls")).toBe("cat <<-EOF\n\tEOF\nls");
    expect(stripHeredocs("cat <<A <<B\n../a\nA\n../b\nB\nls")).toBe("cat <<A <<B\nA\nB\nls");
    expect(stripHeredocs('gh pr create --body "$(cat <<\'EOF\'\n../x\nEOF\n)"')).toBe('gh pr create --body "$(cat <<\'EOF\'\nEOF\n)"');
  });
});

describe("shellView", () => {
  test("blanks message flags and echo strings but keeps a substitution inside them", () => {
    expect(shellView('git commit -m "fix ../x"')).toBe('git commit -m ""');
    expect(shellView("gh pr edit --body='see ../x'")).toBe("gh pr edit --body=''");
    expect(shellView('echo "a ../x"; ls')).toBe('echo ""; ls');
    expect(shellView('git commit -m "$(cat ../y) text"')).toBe('git commit -m "$(cat ../y)"');
  });

  test("leaves other quoted text", () => {
    expect(shellView('bash -c "cat ../x"')).toBe('bash -c "cat ../x"');
  });
});

describe("pathView", () => {
  test("blanks phrases and keeps lone paths, path-like strings and scripts", () => {
    expect(pathView(`rg -n "from '../../tokens'" f`)).toBe('rg -n "" f');
    expect(pathView("sed 's/a b/../c/' f")).toBe("sed '' f");
    expect(pathView('cat "../x"')).toBe('cat "../x"');
    expect(pathView('cat "../a b/c"')).toBe('cat "../a b/c"');
    expect(pathView('bash -c "cat ../x"')).toBe('bash -c "cat ../x"');
    expect(pathView('ls "$(cat ../y) z"')).toBe('ls "$(cat ../y)"');
  });
});

describe("cdTarget", () => {
  test("reads a plain cd and nothing that expands", () => {
    expect(cdTarget(" cd app/lib ")).toBe("app/lib");
    expect(cdTarget('cd "a b"')).toBe("a b");
    expect(cdTarget("cd -- x")).toBe("x");
    expect(cdTarget("cd $X")).toBeUndefined();
    expect(cdTarget("cd -")).toBeUndefined();
    expect(cdTarget("ls ../x")).toBeUndefined();
  });
});

describe("guard: data is not a command or a path", () => {
  test("heredoc bodies with relative imports, after a cd or not", () => {
    allowed("cd /w/ws1/app/libs/x && python3 - <<'EOF'\nsrc = \"from '../tokens'\"\nEOF");
    allowed("cat > a.ts <<'EOF'\nimport { y } from '../../data/extras';\nEOF");
    allowed("git commit -q -F - <<'EOF'\nfix(x): stop running git checkout main and overbridge rm ws2\nEOF");
  });

  test("message flags and echo text", () => {
    allowed('git commit -m "revert git checkout main; see ../../ws2 and overbridge rm x"');
    allowed("gh pr create --title t --body \"$(cat <<'EOF'\nrun overbridge send x; use --ws name]; ../../ws2\nEOF\n)\"");
    allowed('echo "see ../../ws2/x"');
  });

  test("a quoted search pattern or sed script is no path", () => {
    allowed(`rg -n "from '../../tokens'" libs/x.ts`);
    allowed("sed -i 's#import x from ../../y#z#' a.ts");
  });

  test("a relative path after cd resolves from where the cd led", () => {
    allowed("cd libs/x && rg y ../lib");
    allowed("cd /w/ws1 && rg y app/../app");
  });
});

describe("guard: what still blocks", () => {
  test("a shell heredoc runs its body", () => {
    blocked("bash <<'EOF'\ncat /w/ws2/x\nEOF");
    blocked("sh <<EOF\ngit checkout main\nEOF");
    blocked("bash <<EOF\noverbridge rm ws2\nEOF");
  });

  test("an unterminated heredoc or a quoted << hides nothing", () => {
    blocked("cat <<EOF\ncat /w/ws2/x");
    blocked("echo '<<EOF'\ncat /w/ws2/x\nEOF");
  });

  test("a redirect target on the heredoc line and a substitution in a message still count", () => {
    blocked("cat > /w/ws2/x <<'EOF'\nhi\nEOF");
    blocked('git commit -m "$(cat /w/ws2/secret)"');
  });

  test("a cd out of the workspace, directly or in steps", () => {
    blocked("cd ../../ws2 && ls");
    blocked('cat "../../ws2/a b"');
    blocked('sh -c "cat ../../ws2/x"');
    blocked('ls "$(cat ../../ws2/x) y"');
    blocked("cd /w/ws2");
    blocked("cd .. && cd .. && ls");
    blocked("cd ../.. && rg x ../ws2");
  });

  test("text piped to a shell runs", () => {
    blocked("cat <<EOF | bash\ncat /w/ws2/x\nEOF");
    blocked("cat <<EOF | sh -s\ngit checkout main\nEOF");
    blocked('echo "cat /w/ws2/x" | sh');
    blocked("printf 'git checkout main' | xargs bash -c");
    allowed('echo "see ../../ws2" | tee note.txt');
  });

  test("a cd that may fail does not move the scan", () => {
    blocked("cd missing; cat ../../ws2/x");
    blocked("cd missing || cat ../../ws2/x");
    blocked("cd ../../ws2/..\ncat ../ws2/x");
    allowed("cd libs && cat ../lib/x");
  });

  test("a heredoc marker inside a multi-line quote hides nothing", () => {
    blocked("echo 'a\ncat <<EOF\n'; cat ../../ws2/x\nEOF");
  });

  test("an agy script literal keeps its strings visible", () => {
    const literal: HookInput = { cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command: "", commands: ['echo "hi ../../ws2/x"'] } };

    expect(check(literal, ctx)).toBeDefined();
    allowed('echo "../../ws2/x"');
  });

  test("other quoted scripts and later commands", () => {
    blocked('bash -c "cat /w/ws2/x"');
    blocked('git commit -m ok && git checkout main');
    blocked("overbridge rm ws2");
    blocked("overbridge checkout app x --ws ws2");
    blocked('echo hi; cat ../../ws2/x');
  });
});

describe("backticks in a message flag", () => {
  test.each([
    ['gh pr create --title t --body "Bump `overbridge` now"', "--body"],
    ['git commit -m "fix `foo`"', "-m"],
    ['gh pr edit 5 --body="a `b` c"', "--body"],
  ])("refuses %s", (cmd, flag) => {
    expect(backtickedData(cmd)).toBe(flag);
    expect(check(bash(cmd), ctx)).toContain("backticks");
  });

  test.each([
    "gh pr create --body 'Bump `overbridge` now'",
    'gh pr create --body "Bump \\`overbridge\\` now"',
    'git commit -m "$(cat <<\'EOF\'\nfix `foo`\nEOF\n)"',
    'gh pr create --body "$(cat f.md)"',
    "gh pr create --body-file body.md",
    'echo "a `b`"',
  ])("allows %s", (cmd) => {
    expect(backtickedData(cmd)).toBeUndefined();
    allowed(cmd);
  });
});
