import { isJsonObject, isJsonString, type JsonObject } from "../json";
import type { ProjectManagement } from "../project-config";
import { fail, run, type RunResult } from "../util";
import { type ItemFacts, type ItemNode, ItemStatus, namer, type Provider, type ProviderFactory, type WorkItem } from "./provider";

interface AssignedIssue {
  number: number;
  title: string;
  url: string;
}

export type Runner = (cmd: string[], opts?: { cwd?: string }) => RunResult;

const REPO_RE = /^[\w.-]+\/[\w.-]+$/;

/** How many issues above an item `facts` climbs at most: a guard against a runaway chain, well above any real hierarchy. */
const MAX_ANCESTORS = 10;

/** A REST issue URL: its `owner/repo` and number. */
const ISSUE_API_RE = /\/repos\/([\w.-]+\/[\w.-]+)\/issues\/(\d+)$/;

const NUMBER_RE = /^\d+$/;

/** What the issue helpers share: the `gh` runner and the repo the provider works in. */
interface IssueContext {
  gh: (args: string[]) => RunResult;
  repo: () => string;
}

const bare = (id: string): string => id.replace(/^#/, "");

/** An issue from the REST API at `path`, or undefined when it can't be read or is a pull request. */
function restIssue(ctx: IssueContext, path: string): JsonObject | undefined {
  const r = ctx.gh(["api", path]);

  if (!r.ok || !r.stdout) {
    return undefined;
  }

  try {
    const v: unknown = JSON.parse(r.stdout);

    return isJsonObject(v) && v.pull_request === undefined ? v : undefined;
  } catch {
    return undefined;
  }
}

/** An issue's id in `ItemFacts.ancestors`: `owner/repo#n`, lowercased. */
const issueId = (ownerRepo: string, n: string) => `${ownerRepo}#${n}`.toLowerCase();

/** The `owner/repo#n` ids of the issues above `issue`, nearest first, lowercased; `seen` starts with the item itself. */
function ancestorsOf(ctx: IssueContext, issue: JsonObject, seen: readonly string[]): string[] {
  const m = isJsonString(issue.parent_issue_url) ? ISSUE_API_RE.exec(issue.parent_issue_url) : undefined;
  const ownerRepo = m?.[1];
  const n = m?.[2];

  if (!ownerRepo || !n || seen.length > MAX_ANCESTORS) {
    return [];
  }

  const parentId = issueId(ownerRepo, n);

  if (seen.includes(parentId)) {
    return [];
  }

  const parent = restIssue(ctx, `repos/${ownerRepo}/issues/${n}`);

  return [parentId, ...(parent ? ancestorsOf(ctx, parent, [...seen, parentId]) : [])];
}

const linkOf = (ctx: IssueContext, id: string): string => `https://github.com/${ctx.repo()}/issues/${bare(id)}`;

function lineageOf(ctx: IssueContext, id: string): ItemNode[] {
  const n = bare(id);

  // the id goes into a URL path, so anything but a number could reach another endpoint
  if (!NUMBER_RE.test(n)) {
    return [];
  }

  const r = ctx.gh(["api", `repos/${ctx.repo()}/issues/${n}`]);

  if (!r.ok || !r.stdout) {
    return [];
  }

  try {
    const v: unknown = JSON.parse(r.stdout);

    // the issues endpoint also answers for a pull request, which is not a work item
    if (!isJsonObject(v) || !isJsonString(v.title) || v.pull_request !== undefined) {
      return [];
    }

    return [{ id: n, title: v.title, status: isJsonString(v.state) ? v.state.toLowerCase() : "", url: isJsonString(v.html_url) ? v.html_url : linkOf(ctx, n) }];
  } catch {
    return [];
  }
}

function factsOf(ctx: IssueContext, id: string): ItemFacts | undefined {
  const n = bare(id);

  if (!NUMBER_RE.test(n)) {
    return undefined;
  }

  const issue = restIssue(ctx, `repos/${ctx.repo()}/issues/${n}`);

  if (!issue) {
    return undefined;
  }

  const labels = Array.isArray(issue.labels) ? issue.labels.flatMap((l) => (isJsonObject(l) && isJsonString(l.name) ? [l.name] : [])) : [];

  return { priority: "", labels, ancestors: ancestorsOf(ctx, issue, [issueId(ctx.repo(), n)]) };
}

function assignedOf(ctx: IssueContext, project: string): WorkItem[] {
  const filter = NUMBER_RE.test(project) ? ` project:${ctx.repo().split("/")[0]}/${project}` : "";

  const r = ctx.gh([
    "issue", "list", "-R", ctx.repo(), "--state", "open", "--limit", "100",
    "--search", `assignee:@me${filter}`,
    "--json", "number,title,url",
  ]);

  if (!r.ok) fail(`github: listing assigned issues failed: ${r.stderr || r.stdout}`);

  const rows: AssignedIssue[] = JSON.parse(r.stdout || "[]");

  return rows.map((i): WorkItem => ({ id: String(i.number), title: i.title, url: i.url }));
}

/** One `gh issue view` field of `id`, or undefined when gh fails or prints nothing. */
function viewField(ctx: IssueContext, id: string, field: string, query: string): string | undefined {
  const r = ctx.gh(["issue", "view", bare(id), "-R", ctx.repo(), "--json", field, "-q", query]);

  return r.ok && r.stdout ? r.stdout : undefined;
}

/**
 * GitHub issues through the `gh` CLI, so there is no token to store.
 * `project` is `owner/repo`, or a Projects v2 number: then issues come from the
 * repo checked out in `cwd`, narrowed to that project.
 */
export function githubProvider(config: ProjectManagement, cwd: string, runner: Runner = run): Provider {
  const gh = (args: string[]) => runner(["gh", ...args], { cwd });

  let resolved: string | undefined;

  /** `owner/repo`, looked up from `cwd` the first time a project number needs it. */
  const repo = (): string => {
    if (resolved) return resolved;

    if (REPO_RE.test(config.project)) return (resolved = config.project);
    const r = gh(["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"]);

    if (!r.ok || !r.stdout) fail(`github: cannot tell which repo '${cwd}' belongs to: ${r.stderr || "gh printed nothing"}`);

    return (resolved = r.stdout);
  };

  if (!REPO_RE.test(config.project) && !NUMBER_RE.test(config.project)) {
    fail(`project-management.project '${config.project}': for github expected 'owner/repo' or a project number`);
  }

  // idFromBranch finds the number at the start or after `/` or `#`, followed by `-` or the end
  if (config.branch && !/(?:^|[/#])\{(?:id|number)\}(?:-|$)/.test(config.branch)) {
    fail(`project-management.branch '${config.branch}': for github, {number} must start the name or follow '/' or '#', and be followed by '-' or the end`);
  }

  const ctx: IssueContext = { gh, repo };
  const names = namer(config, { branch: "{number}-{slug}", workspace: "gh-{repo}-{number}" }, bare, (id) => provider.itemTypes(id));

  const provider: Provider = {
    name: "github",

    // `123-title`, `feat/123-title`, `fix/#123`, `#123`
    idFromBranch: (branch) => /(?:^|[/#])(\d{1,7})(?:-|$)/.exec(branch)?.[1],

    link: (id) => linkOf(ctx, id),

    title: (id) => viewField(ctx, id, "title", ".title"),

    status(id) {
      const state = viewField(ctx, id, "state", ".state");

      if (state === undefined) {
        return undefined;
      }

      return state === "CLOSED" ? ItemStatus.Done : ItemStatus.Open;
    },

    // REST, not GraphQL: lineage runs per workspace, and every workspace shares one GraphQL budget
    lineage: (id) => lineageOf(ctx, id),

    // GitHub issues have no priority field
    facts: (id) => factsOf(ctx, id),

    assigned: () => assignedOf(ctx, config.project),

    itemTypes(id) {
      const r = gh(["issue", "view", bare(id), "-R", repo(), "--json", "labels", "-q", ".labels[].name"]);

      return r.ok ? r.stdout.split("\n").filter(Boolean) : [];
    },

    ...names,
  };

  return provider;
}

export const githubFactory: ProviderFactory = (config, cwd, runner) => githubProvider(config, cwd, runner);
