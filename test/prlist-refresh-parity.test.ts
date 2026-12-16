import { expect, test } from "bun:test";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { probeCommand } from "../src/prlist-probe";
import { detailCommand, graphqlCommand, searchQuery } from "../src/prs-refresh";
import { reviewCommand, searchString } from "../src/review-batch";

// `overbridge prs refresh` and `reviews refresh` over the fixture in crates/ob-cli/tests/prlist, with a fake `gh` first on PATH.
// The files in `expected` are what this CLI writes and the commands it sends; crates/ob-cli/tests/prlist_refresh.rs requires the Rust
// refresh to write and send the same. `UPDATE_GOLDEN=1` rewrites them.
const fixture = join(import.meta.dir, "..", "crates", "ob-cli", "tests", "prlist");
const cli = join(import.meta.dir, "..", "src", "cli.ts");

/** The clock is the only thing that differs between two runs. */
const unclocked = (text: string) => text.replace(/("(?:at|fullAt|realAt)": ?)\d+/g, (_, key: string) => `${key}0`).replace(/("seenAt": ?")(?!1999)[^"]*"/g, (_, key: string) => `${key}NOW"`);

const FILES = ["prlist-prs.json", "prlist-reviews.json", "notif-probe.json", "values.json"];

/** The steps run in order over one root: [name, args, FAKE_GH]. */
const STEPS: [string, string[], string][] = [
  ["prs-first", ["prs", "refresh"], ""],
  ["prs-keep", ["prs", "refresh"], ""],
  ["prs-force", ["prs", "refresh", "--force"], ""],
  ["prs-probe-fails", ["prs", "refresh"], "probe-fail"],
  ["prs-details-fail", ["prs", "refresh", "--force"], "details-fail"],
  ["prs-recovers", ["prs", "refresh"], ""],
  ["reviews-first", ["reviews", "refresh"], ""],
  ["reviews-keep", ["reviews", "refresh"], ""],
  ["reviews-search-fails", ["reviews", "refresh", "--force"], "reviews-fail"],
  ["reviews-probe-fails", ["reviews", "refresh"], "probe-fail"],
];

function golden(name: string, text: string) {
  const want = join(fixture, "expected", name);

  if (process.env.UPDATE_GOLDEN) writeFileSync(want, text);
  else expect({ name, text }).toEqual({ name, text: readFileSync(want, "utf8") });
}

test("the refresh commands send the commands the Rust refresh must", () => {
  const commands = {
    search: graphqlCommand(["Acme", "b"], 7, 1_800_000_000_000),
    searchNoOrgs: graphqlCommand([], 100, 1_800_000_000_000),
    searchQuery: searchQuery(["Acme"]),
    details: detailCommand(["I1", "I2"]),
    probe: probeCommand("is:pr x"),
    review: reviewCommand("me", "Acme", 3),
    reviewNoOrg: reviewCommand("me", undefined, 50),
    reviewSearch: searchString("me", "Acme"),
  };

  golden("commands.json", `${JSON.stringify(commands, null, 2)}\n`);
});

test("prs and reviews refresh write the caches, the notification state and the log lines the Rust refresh must", () => {
  const dir = mkdtempSync(join(tmpdir(), "prlist-parity-"));

  try {
    const root = join(dir, "root");
    cpSync(join(fixture, "root"), root, { recursive: true });
    mkdirSync(join(dir, "gh"));

    const steps = STEPS.map(([name, args, fake]) => {
      const env: Record<string, string | undefined> = {
        ...process.env,
        PATH: `${join(fixture, "bin")}:${process.env.PATH}`,
        OVERBRIDGE_ROOT: root,
        OVERBRIDGE_NAME: "",
        OVERBRIDGE_RUST_CLI: "off",
        GH_CONFIG_DIR: join(dir, "gh"),
        GH_TOKEN: undefined,
        GITHUB_TOKEN: undefined,
        FAKE_GH: fake,
      };

      const p = Bun.spawnSync({ cmd: ["bun", cli, ...args], env, cwd: root, stdout: "pipe", stderr: "pipe" });
      const files = Object.fromEntries(FILES.map((f) => [f, existsSync(join(root, ".overbridge", f)) ? unclocked(readFileSync(join(root, ".overbridge", f), "utf8")) : null]));

      return { name, args, fake, exit: p.exitCode, stdout: p.stdout.toString(), stderr: p.stderr.toString(), files };
    });

    golden("steps.json", `${JSON.stringify(steps, null, 2)}\n`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
