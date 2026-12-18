import { isJsonObject, isJsonString, type JsonValue } from "../json";
import type { ProjectManagement } from "../project-config";
import { fail, run } from "../util";
import type { Runner } from "./github";
import { hasCommentLine, type ItemNode, ItemStatus, namer, type Provider, type ProviderFactory, type WorkItem } from "./provider";

const KEY_RE = /^[A-Z][A-Z0-9_]*$/;

/** The string at `path` below a parsed JSON value, or undefined when any step is missing or the end is not a string. */
const textAt = (root: JsonValue | undefined, path: string[]): string | undefined => {
  let node = root;

  for (const key of path) {
    if (!isJsonObject(node)) return undefined;
    node = node[key];
  }

  return isJsonString(node) ? node : undefined;
};

/** How many levels `lineage` climbs at most: Initiative, Epic, Task and Subtask, plus one spare level. */
const MAX_LINEAGE = 5;

/** How many tickets above an item `facts` climbs at most: a guard against a runaway chain, well above any real hierarchy. */
const MAX_ANCESTORS = 10;

const escapeRegex = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** What the provider's methods share: the project key, the site's base URL, and `jira-cli` in the repo's folder. */
interface JiraCli {
  key: string;
  base: string | undefined;
  jira: (args: string[]) => ReturnType<Runner>;
  /** `123` and `eng-123` both become `ENG-123`. */
  normalize: (id: string) => string;
}

const browseUrl = (c: JiraCli, id: string): string => (c.base ? `${c.base}/browse/${id}` : "");

const parseItems = (json: string): { key: string; summary: string }[] => {
  const rows: unknown = JSON.parse(json || "[]");

  return (Array.isArray(rows) ? rows : []).flatMap((row) => {
    const rowKey = textAt(isJsonObject(row) ? row : undefined, ["key"]);

    return rowKey === undefined ? [] : [{ key: rowKey, summary: textAt(isJsonObject(row) ? row : undefined, ["fields", "summary"]) ?? "" }];
  });
};

/** The fields of a ticket as `jira issue view --raw` prints it that the provider reads. */
type Raw = { summary?: string; issueType?: string; statusCategory?: string; status?: string; parent?: string; priority?: string; labels: string[] };

/** The paths of `jira issue view --raw` JSON that fill each optional field of a `Raw`. */
type RawField = "summary" | "issueType" | "statusCategory" | "status" | "parent" | "priority";

const RAW_PATHS: Record<RawField, string[]> = {
  summary: ["fields", "summary"],
  issueType: ["fields", "issuetype", "name"],
  statusCategory: ["fields", "status", "statusCategory", "key"],
  status: ["fields", "status", "name"],
  parent: ["fields", "parent", "key"],
  priority: ["fields", "priority", "name"],
};

const RAW_FIELDS: readonly RawField[] = ["summary", "issueType", "statusCategory", "status", "parent", "priority"];

function parseRaw(stdout: string): Raw {
  const parsed: unknown = JSON.parse(stdout);
  const root = isJsonObject(parsed) ? parsed : undefined;
  const labels = isJsonObject(root?.fields) && Array.isArray(root.fields.labels) ? root.fields.labels.filter(isJsonString) : [];
  const raw: Raw = { labels };

  for (const field of RAW_FIELDS) {
    const value = textAt(root, RAW_PATHS[field]);

    if (value !== undefined) raw[field] = value;
  }

  return raw;
}

/** The ticket, or undefined when it can't be read. */
function viewTicket(c: JiraCli, id: string): Raw | undefined {
  const r = c.jira(["issue", "view", c.normalize(id), "--raw"]);

  if (!r.ok) return undefined;

  try {
    return parseRaw(r.stdout);
  } catch {
    return undefined;
  }
}

/** `key` and its parents, top first; stops at a ticket it can't read, a loop or `MAX_LINEAGE` levels. */
function climb(c: JiraCli, key: string, seen: readonly string[]): ItemNode[] {
  if (seen.length >= MAX_LINEAGE || seen.includes(key)) {
    return [];
  }

  const raw = viewTicket(c, key);

  if (!raw) {
    return [];
  }

  const node: ItemNode = { id: key, title: raw.summary ?? "", status: raw.status ?? "", url: browseUrl(c, key) };

  return [...(raw.parent ? climb(c, raw.parent, [...seen, key]) : []), node];
}

/** `parent` and the keys above it, nearest first; each ticket names its parent, so an unreadable ticket still counts. `seen` starts with the item. */
function ancestorsOf(c: JiraCli, parent: string | undefined, seen: readonly string[]): string[] {
  if (!parent || seen.includes(parent) || seen.length > MAX_ANCESTORS) {
    return [];
  }

  return [parent, ...ancestorsOf(c, viewTicket(c, parent)?.parent, [...seen, parent])];
}

type ReadMethods = Pick<Provider, "idFromBranch" | "link" | "title" | "itemTypes" | "status" | "lineage" | "facts" | "assigned" | "parentOf">;

function readMethods(c: JiraCli): ReadMethods {
  return {
    idFromBranch(branch) {
      // only this project's key: other keys in a branch name belong to other projects
      const m = new RegExp(`(?:^|[^A-Za-z0-9])(${escapeRegex(c.key)}-\\d+)(?![0-9])`, "i").exec(branch);

      return m?.[1]?.toUpperCase();
    },

    link(id) {
      if (!c.base) fail("jira: set project-management.url in overbridge.yml (e.g. https://example.atlassian.net) to build ticket links");

      return `${c.base}/browse/${c.normalize(id)}`;
    },

    title: (id) => viewTicket(c, id)?.summary || undefined,

    itemTypes(id) {
      const type = viewTicket(c, id)?.issueType;

      return type ? [type] : [];
    },

    status(id) {
      const category = viewTicket(c, id)?.statusCategory;

      if (!category) {
        return undefined;
      }

      return category === "done" ? ItemStatus.Done : ItemStatus.Open;
    },

    lineage: (id) => climb(c, c.normalize(id), []),

    facts(id) {
      const ticket = c.normalize(id);
      const raw = viewTicket(c, ticket);

      if (!raw) {
        return undefined;
      }

      return { priority: raw.priority ?? "", labels: raw.labels, ancestors: ancestorsOf(c, raw.parent, [ticket]) };
    },

    assigned() {
      const jql = `project = ${c.key} AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic`;
      const r = c.jira(["issue", "list", "--jql", jql, "--raw"]);

      if (!r.ok) fail(`jira: listing assigned tickets failed: ${r.stderr || r.stdout}`);

      return parseItems(r.stdout).map((i): WorkItem => ({ id: i.key, title: i.summary, url: browseUrl(c, i.key) }));
    },

    // an unreadable ticket throws: answering "no parent" would file the gap with none
    parentOf(id) {
      const raw = viewTicket(c, id);

      if (!raw) fail(`jira: reading ${c.normalize(id)} failed`);

      return raw.parent;
    },
  };
}

type WriteMethods = Pick<Provider, "createItem" | "updateItemBody" | "closeItem" | "commentItem" | "findByBody">;

function writeMethods(c: JiraCli, config: ProjectManagement): WriteMethods {
  return {
    createItem(item) {
      const args = ["issue", "create", "-p", c.key, "-t", config.issueType ?? "Task", "-s", item.title, "-b", item.body, "--no-input"];

      for (const label of item.labels ?? []) args.push("-l", label);

      if (item.parent) args.push("-P", c.normalize(item.parent));
      const r = c.jira(args);

      if (!r.ok) fail(`jira: creating the ticket failed: ${r.stderr || r.stdout}`);
      // jira-cli prints the new ticket's browse URL on the last line
      const id = /\b([A-Z][A-Z0-9_]*-\d+)\s*$/.exec(r.stdout)?.[1];

      if (!id) fail(`jira: jira-cli created a ticket but printed no key: ${r.stdout}`);

      return { id, title: item.title, url: browseUrl(c, id) };
    },

    updateItemBody(id, body) {
      const r = c.jira(["issue", "edit", c.normalize(id), "-b", body, "--no-input"]);

      if (!r.ok) fail(`jira: updating ${c.normalize(id)} failed: ${r.stderr || r.stdout}`);
    },

    // jira-cli can't list transitions, so the target state is the common one; a workflow that names it otherwise fails with jira's own message
    closeItem(id) {
      const r = c.jira(["issue", "move", c.normalize(id), "Done"]);

      if (!r.ok) fail(`jira: moving ${c.normalize(id)} to Done failed: ${r.stderr || r.stdout}`);
    },

    commentItem(id, text) {
      const ticket = c.normalize(id);
      const existing = c.jira(["issue", "view", ticket, "--comments", "50", "--plain"]);

      if (existing.ok && hasCommentLine(existing.stdout, text)) {
        return false;
      }

      const r = c.jira(["issue", "comment", "add", ticket, text, "--no-input"]);

      if (!r.ok) fail(`jira: commenting on ${ticket} failed: ${r.stderr || r.stdout}`);

      return true;
    },

    findByBody(phrase) {
      const jql = `project = ${c.key} AND text ~ "\\"${phrase.replace(/["\\]/g, "")}\\""`;
      const r = c.jira(["issue", "list", "--jql", jql, "--raw"]);

      if (!r.ok) fail(`jira: searching for '${phrase}' failed: ${r.stderr || r.stdout}`);

      // `text ~` is a fuzzy search: keep only a ticket whose own fields hold the phrase
      const hit = parseItems(r.stdout).find((row) => {
        const v = c.jira(["issue", "view", row.key, "--raw"]);

        // a failed read must stop the step: "not found" would file the gap again
        if (!v.ok) fail(`jira: reading ${row.key} failed: ${v.stderr || v.stdout}`);

        return v.stdout.includes(phrase);
      });

      return hit ? { id: hit.key, title: hit.summary, url: browseUrl(c, hit.key) } : undefined;
    },
  };
}

/**
 * Jira through `jira-cli`. `project` is the project key; a bare number means
 * `<KEY>-<n>`. `url` (the site's base URL) is needed only for `link`.
 */
export function jiraProvider(config: ProjectManagement, cwd: string, runner: Runner = run): Provider {
  const key = config.project.toUpperCase();

  if (!KEY_RE.test(key)) fail(`project-management.project '${config.project}': for jira expected a project key like ENG`);

  const c: JiraCli = {
    key,
    base: config.url?.replace(/\/+$/, ""),
    jira: (args) => runner(["jira", ...args], { cwd }),
    normalize: (id) => (/^\d+$/.test(id) ? `${key}-${id}` : id.toUpperCase()),
  };

  const names = namer(config, { branch: "feat/{id}-{slug}", workspace: "{id}" }, c.normalize, (id) => provider.itemTypes(id));

  const provider: Provider = { name: "jira", ...readMethods(c), ...names, ...writeMethods(c, config) };

  return provider;
}

export const jiraFactory: ProviderFactory = (config, cwd) => jiraProvider(config, cwd);
