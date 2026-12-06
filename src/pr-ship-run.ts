import { existsSync, readFileSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { ArtifactKind, registerArtifact } from "./artifacts";
import { audit } from "./audit";
import { prChecksTarget, recordPr } from "./commands";
import { AuditAction } from "./history";
import { isJsonObject, numberField, parseJson, stringField } from "./json";
import { currentWorkspace, repoOf } from "./paths";
import { statusFor } from "./pr-status-cmd";
import { prShip, type ShipOptions, type ShipPr, type ShipResult } from "./pr-ship";
import { readReviewed } from "./review-run";
import { slugOfDir } from "./repo-slug";
import { shipPrepare } from "./ship-run";
import { stackVerifyBelow } from "./stack-verify-run";
import { worktreeTree } from "./turn-snapshot";
import { fail, run, spawnCwd } from "./util";

const COPILOT = "copilot-pull-request-reviewer[bot]";

/** The real git and `gh` behind `overbridge pr ship`, run in the current worktree. */
export function prShipRun(o: Omit<ShipOptions, "repo">): Promise<ShipResult> {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || fail("run this from inside a repo worktree");
  const repo = repoOf(dir) ?? fail("this worktree is not in a registered repo");
  const slug = slugOfDir(dir) ?? fail("origin is not a GitHub repo");
  const ws = currentWorkspace();
  const sh = (cmd: string[]) => run(cmd, { cwd: dir });

  // the body goes in on stdin: no temp file to leave behind and no quoting
  const withBody = (cmd: string[], body: string) => {
    const p = Bun.spawnSync({ cmd: [...cmd, "--body-file", "-"], cwd: spawnCwd(dir), stdin: Buffer.from(body), stdout: "pipe", stderr: "pipe" });

    return { ok: p.exitCode === 0, code: p.exitCode ?? 1, stdout: p.stdout.toString().trim(), stderr: p.stderr.toString().trim() };
  };

  const view = (): ShipPr | undefined => {
    const r = sh(["gh", "pr", "view", "--json", "number,url,isDraft,baseRefName,title,body,state"]);

    if (!r.ok) return undefined;
    const v = parseJson(r.stdout);

    // a branch's merged or closed PR is not this change's PR: a reused branch opens a new one
    if (!isJsonObject(v) || stringField(v, "state") !== "OPEN") return undefined;
    const number = numberField(v, "number");
    const url = stringField(v, "url");

    return number === undefined || url === undefined ? undefined : { number, url, isDraft: v["isDraft"] === true, baseRefName: stringField(v, "baseRefName") ?? "", title: stringField(v, "title") ?? "", body: stringField(v, "body") ?? "" };
  };

  const coderabbitConfig = [".coderabbit.yaml", ".coderabbit.yml"].map((f) => join(dir, f)).find(existsSync);

  return prShip(
    { ...o, repo },
    {
      prepare: shipPrepare,
      reviewed: () => {
        const tree = worktreeTree(dir);

        return tree !== undefined && readReviewed()[dir] === tree;
      },
      body: (file) => {
        const path = isAbsolute(file) ? file : resolve(process.cwd(), file);

        return existsSync(path) ? readFileSync(path, "utf8") : fail(`body file ${file} does not exist`);
      },
      verifyStack: () => {
        try {
          const v = stackVerifyBelow(false, undefined);

          return { ok: v.ok, why: v.layers.flatMap((l) => (l.stop === undefined ? [] : [l.branch + ": " + l.stop])).join("; ") };
        } catch (e) {
          return { ok: false, why: e instanceof Error ? e.message : String(e) };
        }
      },
      push: (stacked) => sh(stacked ? ["gh", "stack", "push"] : ["git", "push", "-u", "origin", "HEAD"]),
      create: (a) => withBody(["gh", "pr", "create", ...(a.draft ? ["--draft"] : []), "--title", a.title, ...(a.base === undefined ? [] : ["--base", a.base])], a.body),
      submit: (open) => sh(["gh", "stack", "submit", "--auto", ...(open ? ["--open"] : [])]),
      view,
      edit: (n, a) => {
        const args = ["gh", "pr", "edit", String(n), ...(a.title === undefined ? [] : ["--title", a.title]), ...(a.base === undefined ? [] : ["--base", a.base])];

        return a.body === undefined ? sh(args) : withBody(args, a.body);
      },
      ready: (n) => sh(["gh", "pr", "ready", String(n)]),
      record: () => recordPr(repo),
      copilot: (n) => {
        const r = sh(["gh", "api", "-X", "POST", `repos/${slug}/pulls/${n}/requested_reviewers`, "-f", `reviewers[]=${COPILOT}`]);

        return r.ok ? "requested" : "not requested: " + (r.stderr.split("\n")[0] || "gh api failed");
      },
      coderabbit: (n, draft) => {
        if (coderabbitConfig === undefined) return "skipped: the repo has no CodeRabbit config";

        if (!draft) return "skipped: it reviews a ready PR on its own";

        if (/^\s+drafts:\s*true\b/m.test(readFileSync(coderabbitConfig, "utf8"))) return "skipped: the config reviews drafts on its own";
        const asked = sh(["gh", "api", `repos/${slug}/issues/${n}/comments`, "--jq", '[.[] | select(.body | test("@coderabbitai review"))] | length']);
        const reviews = sh(["gh", "api", `repos/${slug}/pulls/${n}/reviews`, "--jq", '[.[] | select(.user.login | test("coderabbit"; "i"))] | length']);

        if (!asked.ok || !reviews.ok) return "skipped: could not tell whether it was asked already";

        if (Number(asked.stdout) > 0 || Number(reviews.stdout) > 0) return "skipped: already asked or reviewed";
        const r = sh(["gh", "pr", "comment", String(n), "--body", "@coderabbitai review"]);

        return r.ok ? "asked" : "not asked: " + (r.stderr.split("\n")[0] || "gh pr comment failed");
      },
      artifact: (title, body) => void registerArtifact(ws ?? fail("no workspace"), ArtifactKind.PrBody, title, body),
      status: async () => {
        const pr = view();

        return statusFor(prChecksTarget(repo, pr === undefined ? undefined : String(pr.number)), true);
      },
      audit: (ok, target, detail) => {
        if (ws !== undefined) audit(ws, AuditAction.PrShip, target, ok, detail);
      },
    },
  );
}
