/**
 * The differential oracle for `crates/ob-shellview`: runs the real TypeScript `shellView`/`bashPattern` family over commands and writes
 * what they return as JSONL, one case per line. The Rust crate replays the same lines (`cargo test -p ob-shellview` for the committed
 * corpus, `just rust-shellview-diff` for a large generated run) and must produce the same object for each.
 *
 *   bun tools/shellview-corpus.ts --seed 1 --count 1000000     generate and record
 *   bun tools/shellview-corpus.ts --cases pinned.jsonl         first record the cases in a file (one JSON case per line)
 */
import { readFileSync } from "node:fs";
import { bashPattern, failureClass, outputSize, scriptProfile } from "../src/bash-pattern";
import type { JsonObject, JsonValue } from "../src/json";
import { backtickedData, cdTarget, pathView, shellView, stripHeredocs } from "../src/shell-view";

export type Case = { k: "cmd"; cmd: string } | { k: "fail"; err: string; int: boolean } | { k: "size"; resp?: JsonValue };

/** What TypeScript returns for one case: the contract the Rust side must match. */
export function record(c: Case) {
  if (c.k === "fail") return { ...c, cls: failureClass(c.err, c.int) };

  if (c.k === "size") return { ...c, size: outputSize(c.resp) ?? null };

  const view = shellView(c.cmd);
  const { pattern, segs, pipes } = bashPattern(c.cmd);

  return {
    ...c,
    strip: stripHeredocs(c.cmd),
    bt: backtickedData(c.cmd) ?? null,
    view,
    path: pathView(view),
    cd: cdTarget(c.cmd) ?? null,
    pat: pattern.toWellFormed(),
    segs,
    pipes,
    script: scriptProfile(c.cmd) ?? null,
  };
}

/** mulberry32: a seeded generator, so a corpus is reproducible. */
function rng(seed: number): () => number {
  let a = seed >>> 0;

  return () => {
    a = (a + 0x6d2b79f5) >>> 0;

    let t = Math.imul(a ^ (a >>> 15), 1 | a);

    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;

    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const PROGRAMS = ["git", "gh", "rg", "sed", "cat", "ls", "bun", "bunx", "npm", "nx", "overbridge", "cargo", "docker", "kubectl", "python3", "node", "bash", "sh", "xargs", "env", "timeout", "sudo", "echo", "printf", "cd", "jq", "curl", "mysql", "just", "./run.sh", "/usr/bin/env", "'quoted prog'", '"dq prog"', "FOO=1", "tmux", "make", "pnpm", "nice", "time", "perl", "ruby", "deno", "python3.12", "eval", "source", ".", "fd", "bat", "wc"];
const SUBS = ["status", "add", "commit", "pr", "view", "check", "shell", "run", "test", "build", "issue", "review", "plan", "stack", "api", "compose", "-c", "--", "x", "exec", "list", "ci", "ship", "config", "repo", "server", "stats", "watch", "silence", "mods", "prs", "Upper", "snake_case", "a:b"];
const FLAGS = ["-a", "-A", "-n", "-pSECRET", "-abc", "-abcdef", "--flag", "--flag=value", "--token=zzz", "--a-b", "--", "-", "-x=1", "-m", "--message", "--body", "--title", "-c", "-e", "-F", "--run", "--command", "--why", "--diff", "--comment", "--notes", "-f=", "--=x", "-1", "-é"];
const PATHS = ["src/a.ts", "./x", "../y", "/tmp/z", "~/w", "a.b", "dir/", "x.tar.gz", "a/b/c.json", "../../up", "/", "..", "file.verylongext", ".hidden", "foo.", "a/.b", "~", '"../quoted"', "'/abs path/x'", "$HOME/x", "a b"];
const MISC = ["123", "-5", "0", "abc1234def", "deadbeef", "DEADBEEF1", "1234567", "https://x.test/a?b=c", "HTTP://UP.TEST", "$X", "${Y}", "$(echo hi)", "\x60cmd\x60", "VAR=1", "A=b=c", "web:test", "web:foo", "pioneer:lint", "a/b:build", "2>&1", ">out", ">>log", "&>all", "<in", "1>&2", ".a.b", ".jq.filter", "é", "日本語", "😀", "a😀b", "\u{a0}", "x\u{2028}y", "\u{feff}", "\\ ", '\\"', "\\'", "*", "?", "{a,b}"];
const OPS = [" && ", " || ", "; ", " | ", " & ", "\n", "\n\n", ";", "|", "&&", " |& ", "\n  ", " ;; "];
const BODIES = ["plain text", "uses \x60foo\x60 here", "a $(echo hi) b", "\\\x60escaped\\\x60", "has 'single' inside", "echo done", "../tokens", "overbridge rm x", "multi\nline", "$(cat <<'EOF'\ntext\nEOF\n)", "rm -rf /", "a | bash", "", " ", "x \x60one\x60 and \x60two\x60", "path/like words", "/abs words", "~/home words", "../up words"];
const MSG_FLAGS = ["-m", "--message", "--body", "--title", "--comment", "--notes", "--description", "--subject", "--why", "--diff", "-m=", "--body="];
const HEREDOC_WORDS = ["EOF", "PY", "END", "X_1", "e"];

const SCRIPTS = [
  "import json, os\nfrom pathlib import Path\nd = json.load(open('a.json'))\nopen('b.json', 'w').write(json.dumps(d))",
  "import sys\nprint(sys.argv)",
  "const fs = require('node:fs');\nconst x = require(\"./local\");\nfs.writeFileSync('a', JSON.stringify(1));",
  "import { a } from '@scope/pkg/sub';\nimport b from './b';\nconsole.log(Bun.file('x'))",
  "import os\nfor f in os.listdir('.'):\n  open(f)\nPath('x').write_text('y')",
  "puts 1",
  "",
];

const picker = (r: () => number) => <T>(xs: readonly T[]): T => xs[Math.floor(r() * xs.length)]!;

function quoted(r: () => number, body: string): string {
  return r() < 0.5 ? `"${body.replaceAll('"', '\\"')}"` : `'${body.replaceAll("'", "")}'`;
}

function generate(r: () => number): string {
  const pick = picker(r);

  const word = (): string => {
    const x = r();

    if (x < 0.25) return pick(FLAGS);

    if (x < 0.5) return pick(PATHS);

    if (x < 0.75) return pick(MISC);

    if (x < 0.85) return pick(SUBS);

    if (x < 0.93) return quoted(r, pick(BODIES));

    return pick(PROGRAMS);
  };

  const simple = (): string => {
    const parts = [pick(PROGRAMS)];

    if (r() < 0.6) parts.push(pick(SUBS));

    if (r() < 0.2) parts.push(pick(SUBS));

    for (let i = Math.floor(r() * 5); i > 0; i--) parts.push(word());

    if (r() < 0.1) parts.unshift(pick(["FOO=1", "A=b", 'X="q v"']));

    if (r() < 0.07) parts.splice(2, 0, "--");

    return parts.join(r() < 0.9 ? " " : pick(["  ", "\t", "\u{a0}"]));
  };

  const message = (): string => {
    const flag = pick(MSG_FLAGS);
    const sep = flag.endsWith("=") ? "" : pick([" ", " ", "  ", "="]);

    return `${pick(["git commit", "gh pr create", "overbridge request"])} ${flag}${sep}${quoted(r, pick(BODIES))}`;
  };

  const heredoc = (): string => {
    const w = pick(HEREDOC_WORDS);
    const head = pick(["cat", "python3 -", "git commit -F -", "bash", "sh", "eval", "xargs", "cat | bash", "FOO=1 cat", "node -", "tee x", "", "source", "env bash", "/bin/sh", "echo \x60cat", "$(cat", 'x "$(cat', "echo 'it"]);
    const style = pick(["", "'", '"', "\\", "-", "-'", "- "]);
    const op = style.startsWith("-") ? "<<-" : "<<";
    const word2 = style.includes("'") ? `'${w}'` : style === '"' ? `"${w}"` : style === "\\" ? `\\${w}` : style === "- " ? ` ${w}` : w;
    const body = r() < 0.5 ? pick(SCRIPTS) : pick(BODIES);
    const term = r() < 0.12 ? "" : r() < 0.2 ? "\t" + w : w;
    const tail = r() < 0.3 ? " | " + pick(["bash", "sh", "cat", "xargs rm", "jq .a", "sudo tee x"]) : "";

    return head + " " + op + word2 + tail + "\n" + body + (term === "" ? "" : "\n" + term) + (r() < 0.3 ? "\n" + simple() : "");
  };

  const script = (): string => {
    const interp = pick(["python3", "python", "node", "bun", "ruby", "deno", "perl", "FOO=1 python3", "/usr/bin/python3.11"]);
    const x = r();
    const body = pick(SCRIPTS);

    if (x < 0.3) return interp + " - <<'PY'\n" + body + "\nPY";

    if (x < 0.55) return interp + " -c " + quoted(r, body.replaceAll("\n", "; "));

    if (x < 0.7) return interp + " -e " + quoted(r, body);

    if (x < 0.8) return interp + " -m pytest tests/x.py";

    return interp + " " + pick(["x.py", "script", "a.ts", "run.sh", "-", "x.rb", "dir/y.mjs"]);
  };

  const piece = (): string => {
    const x = r();

    if (x < 0.5) return simple();

    if (x < 0.62) return message();

    if (x < 0.72) return heredoc();

    if (x < 0.8) return script();

    if (x < 0.86) return "cd " + pick(["x", '"a b"', "'q'", "-", "$X", "--  y", "-- z", "a*", "\x60p\x60", "..", "~", '""', "'' ", "a b", "x;y", "\"it's\"", "'a\nb'"]);

    if (x < 0.92) return pick(["echo", "printf", "echo -n", "printf %s"]) + " " + quoted(r, pick(BODIES)) + " " + pick(["", "| bash", "| jq .", "> f", "| sh -s", "&& ls", "| xargs rm"]);

    if (x < 0.95) return pick(["bash", "sh", "zsh", "bash -x"]) + " " + pick(["-c", "-lc", "-xc", "-e"]) + " " + quoted(r, simple() + pick(OPS) + simple());

    if (x < 0.98) return pick(["for f in a b; do", "while true; do", "if x; then", "until y; do", "{", "! foo", "case x in", "time", "sudo", "timeout 5s", "nice -n 5", "xargs -I{}", "env X=1", "npx", "bunx"]) + " " + simple() + pick(["; done", "", "; fi", "\ndone", " ;; esac", " }"]);

    return "overbridge " + pick(["check", "shell"]) + " " + pick(["pioneer", "repo", "$R"]) + " " + pick(["--quiet", "--dir x", "-q"]) + " -- " + simple();
  };

  let cmd = piece();

  for (let n = Math.floor(r() * 3) * (r() < 0.6 ? 1 : 0); n > 0; n--) cmd += pick(OPS) + piece();

  if (r() < 0.04) cmd = Array.from({ length: 30 + Math.floor(r() * 60) }, () => `cmd${Math.floor(r() * 99)} -a`).join(" && ");

  // mutations: the shapes a grammar would not make
  for (let n = r() < 0.25 ? 1 + Math.floor(r() * 3) : 0; n > 0; n--) {
    const at = Math.floor(r() * (cmd.length + 1));
    const chars = [...cmd];
    const noise = pick(["'", '"', "\x60", "\\", "$(", ")", "(", "<<", "<<-", "\n", ";", "|", "&", ">", "<", " ", "\t", "-", "=", "$", "{", "}", "*", "😀", "é", "\u{2028}", "\r", "\x00"]);

    if (r() < 0.7) chars.splice(at, 0, noise);
    else chars.splice(Math.min(at, chars.length - 1), 1 + Math.floor(r() * 3));

    cmd = chars.join("");
  }

  return cmd.toWellFormed();
}

function other(r: () => number): Case {
  const pick = picker(r);

  if (r() < 0.5) {
    const err = pick(["Exit code 2\nunknown option --x", "overbridge check failed [lint] unchanged", "overbridge check failed [timeout]", "Command not found: x", "ENOENT: no such file", "Exit code 137 killed", "permission denied for tool", "HTTP 429 rate limit", "usage: x", "something odd", "", "EXIT CODE 9 not found", "was blocked by a hook", "Exit code x", "merge CONFLICT in a", "PreToolUse:Bash hook error", "syntax error near", "could not resolve host", "does not exist", "no such thing"]);

    return { k: "fail", err, int: r() < 0.1 };
  }

  const text = (): string => pick(["", "a", "a\nb", "a\nb\n", "\n", "😀\n", "x".repeat(Math.floor(r() * 30)), "l1\nl2\nl3\n"]);

  const obj = (d: number): JsonValue => {
    const o: { [k: string]: JsonValue } = {};

    for (const k of ["a", "b", "type", "c", "10", "2"]) {
      if (r() < 0.5) o[k] = r() < 0.6 ? text() : d < 5 && r() < 0.5 ? obj(d + 1) : r() < 0.3 ? [text(), obj(d + 1)] : r() < 0.5 ? 5 : null;
    }

    return o;
  };

  const x = r();

  if (x < 0.15) return { k: "size", resp: pick<JsonValue | undefined>([undefined, null, text(), 5, true, ["a"], []]) };

  if (x < 0.4) {
    const resp: JsonObject = { stdout: r() < 0.9 ? text() : 5 };

    if (r() < 0.5) resp.stderr = text();

    return { k: "size", resp };
  }

  return { k: "size", resp: obj(0) };
}

if (import.meta.main) {
  const arg = (name: string, fallback: string): string => {
    const at = process.argv.indexOf("--" + name);

    return at >= 0 ? (process.argv[at + 1] ?? fallback) : fallback;
  };

  const r = rng(Number(arg("seed", "1")));
  const pinned = arg("cases", "");
  const lines: string[] = [];

  const flush = (): void => {
    if (lines.length) process.stdout.write(lines.join("\n") + "\n");

    lines.length = 0;
  };

  if (pinned) {
    for (const line of readFileSync(pinned, "utf8").split("\n")) {
      if (line === "") continue;

      // SAFETY: pinned.jsonl holds one Case per line, written from this tool's Case type
      lines.push(JSON.stringify(record(JSON.parse(line) as Case)));
    }
  }

  for (let i = 0; i < Number(arg("count", "1000")); i++) {
    lines.push(JSON.stringify(record(r() < 0.03 ? other(r) : { k: "cmd", cmd: generate(r) })));

    if (lines.length >= 2000) flush();
  }

  flush();
}
