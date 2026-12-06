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

/**
 * Jira through `jira-cli`. `project` is the project key; a bare number means
 * `<KEY>-<n>`. `url` (the site's base URL) is needed only for `link`.
 */
export function jiraProvider(config: ProjectManagement, cwd: string, runner: Runner = run): Provider {
  const key = config.project.toUpperCase();

  if (!KEY_RE.test(key)) fail(`project-management.project '${config.project}': for jira expected a project key like ENG`);

  const jira = (args: string[]) => runner(["jira", ...args], { cwd });
  /** `123` and `eng-123` both become `ENG-123`. */
  const normalize = (id: string) => (/^\d+$/.test(id) ? `${key}-${id}` : id.toUpperCase());
  const base = config.url?.replace(/\/+$/, "");

  const items = (json: string): { key: string; summary: string }[] => {
    const rows: unknown = JSON.parse(json || "[]");

    return (Array.isArray(rows) ? rows : []).flatMap((row) => {
      const rowKey = textAt(isJsonObject(row) ? row : undefined, ["key"]);

      return rowKey === undefined ? [] : [{ key: rowKey, summary: textAt(isJsonObject(row) ? row : undefined, ["fields", "summary"]) ?? "" }];
    });
  };

  /** The fields of a ticket as `jira issue view --raw` prints it that the provider reads. */
  type Raw = { summary?: string; issueType?: string; statusCategory?: string; status?: string; parent?: string; priority?: string; labels: string[] };

  /** The ticket, or undefined when it can't be read. */
  const view = (id: string): Raw | undefined => {
    const r = jira(["issue", "view", normalize(id), "--raw"]);

    if (!r.ok) return undefined;

    try {
      const parsed: unknown = JSON.parse(r.stdout);
      const root = isJsonObject(parsed) ? parsed : undefined;
      const labels = isJsonObject(root?.fields) && Array.isArray(root.fields.labels) ? root.fields.labels.filter(isJsonString) : [];
      const raw: Raw = { labels };
      const summary = textAt(root, ["fields", "summary"]);
      const issueType = textAt(root, ["fields", "issuetype", "name"]);
      const statusCategory = textAt(root, ["fields", "status", "statusCategory", "key"]);
      const status = textAt(root, ["fields", "status", "name"]);
      const parent = textAt(root, ["fields", "parent", "key"]);
      const priority = textAt(root, ["fields", "priority", "name"]);

      if (priority !== undefined) {
        raw.priority = priority;
      }

      if (summary !== undefined) raw.summary = summary;

      if (issueType !== undefined) raw.issueType = issueType;

      if (statusCategory !== undefined) raw.statusCategory = statusCategory;

      if (status !== undefined) {
        raw.status = status;
      }

      if (parent !== undefined) {
        raw.parent = parent;
      }

      return raw;
    } catch {
      return undefined;
    }
  };

  /** `key` and its parents, top first; stops at a ticket it can't read, a loop or `MAX_LINEAGE` levels. */
  const climb = (key: string, seen: readonly string[]): ItemNode[] => {
    if (seen.length >= MAX_LINEAGE || seen.includes(key)) {
      return [];
    }

    const raw = view(key);

    if (!raw) {
      return [];
    }

    const node: ItemNode = { id: key, title: raw.summary ?? "", status: raw.status ?? "", url: base ? `${base}/browse/${key}` : "" };

    return [...(raw.parent ? climb(raw.parent, [...seen, key]) : []), node];
  };

  /** `parent` and the keys above it, nearest first; each ticket names its parent, so an unreadable ticket still counts. `seen` starts with the item. */
  const ancestorsOf = (parent: string | undefined, seen: readonly string[]): string[] => {
    if (!parent || seen.includes(parent) || seen.length > MAX_ANCESTORS) {
      return [];
    }

    return [parent, ...ancestorsOf(view(parent)?.parent, [...seen, parent])];
  };

  const names = namer(config, { branch: "feat/{id}-{slug}", workspace: "{id}" }, normalize, (id) => provider.itemTypes(id));

  const provider: Provider = {
    name: "jira",

    idFromBranch(branch) {
      // only this project's key: other keys in a branch name belong to other projects
      const m = new RegExp(`(?:^|[^A-Za-z0-9])(${escapeRegex(key)}-\\d+)(?![0-9])`, "i").exec(branch);

      return m?.[1]?.toUpperCase();
    },

    link(id) {
      if (!base) fail("jira: set project-management.url in overbridge.yml (e.g. https://example.atlassian.net) to build ticket links");

      return `${base}/browse/${normalize(id)}`;
    },

    title: (id) => view(id)?.summary || undefined,

    itemTypes(id) {
      const type = view(id)?.issueType;

      return type ? [type] : [];
    },

    status(id) {
      const category = view(id)?.statusCategory;

      if (!category) {
        return undefined;
      }

      return category === "done" ? ItemStatus.Done : ItemStatus.Open;
    },

    lineage: (id) => climb(normalize(id), []),

    facts(id) {
      const ticket = normalize(id);
      const raw = view(ticket);

      if (!raw) {
        return undefined;
      }

      return { priority: raw.priority ?? "", labels: raw.labels, ancestors: ancestorsOf(raw.parent, [ticket]) };
    },

    assigned() {
      const jql = `project = ${key} AND assignee = currentUser() AND statusCategory != Done AND issuetype != Epic`;
      const r = jira(["issue", "list", "--jql", jql, "--raw"]);

      if (!r.ok) fail(`jira: listing assigned tickets failed: ${r.stderr || r.stdout}`);

      return items(r.stdout).map((i): WorkItem => ({ id: i.key, title: i.summary, url: base ? `${base}/browse/${i.key}` : "" }));
    },

    ...names,

    createItem(item) {
      const args = ["issue", "create", "-p", key, "-t", config.issueType ?? "Task", "-s", item.title, "-b", item.body, "--no-input"];

      for (const label of item.labels ?? []) args.push("-l", label);

      if (item.parent) args.push("-P", normalize(item.parent));
      const r = jira(args);

      if (!r.ok) fail(`jira: creating the ticket failed: ${r.stderr || r.stdout}`);
      // jira-cli prints the new ticket's browse URL on the last line
      const id = /\b([A-Z][A-Z0-9_]*-\d+)\s*$/.exec(r.stdout)?.[1];

      if (!id) fail(`jira: jira-cli created a ticket but printed no key: ${r.stdout}`);

      return { id, title: item.title, url: base ? `${base}/browse/${id}` : "" };
    },

    updateItemBody(id, body) {
      const r = jira(["issue", "edit", normalize(id), "-b", body, "--no-input"]);

      if (!r.ok) fail(`jira: updating ${normalize(id)} failed: ${r.stderr || r.stdout}`);
    },

    // an unreadable ticket throws: answering "no parent" would file the gap with none
    parentOf(id) {
      const raw = view(id);

      if (!raw) fail(`jira: reading ${normalize(id)} failed`);

      return raw.parent;
    },

    // jira-cli can't list transitions, so the target state is the common one; a workflow that names it otherwise fails with jira's own message
    closeItem(id) {
      const r = jira(["issue", "move", normalize(id), "Done"]);

      if (!r.ok) fail(`jira: moving ${normalize(id)} to Done failed: ${r.stderr || r.stdout}`);
    },

    commentItem(id, text) {
      const ticket = normalize(id);
      const existing = jira(["issue", "view", ticket, "--comments", "50", "--plain"]);

      if (existing.ok && hasCommentLine(existing.stdout, text)) {
        return false;
      }

      const r = jira(["issue", "comment", "add", ticket, text, "--no-input"]);

      if (!r.ok) fail(`jira: commenting on ${ticket} failed: ${r.stderr || r.stdout}`);

      return true;
    },

    findByBody(phrase) {
      const jql = `project = ${key} AND text ~ "\\"${phrase.replace(/["\\]/g, "")}\\""`;
      const r = jira(["issue", "list", "--jql", jql, "--raw"]);

      if (!r.ok) fail(`jira: searching for '${phrase}' failed: ${r.stderr || r.stdout}`);

      // `text ~` is a fuzzy search: keep only a ticket whose own fields hold the phrase
      const hit = items(r.stdout).find((row) => {
        const v = jira(["issue", "view", row.key, "--raw"]);

        // a failed read must stop the step: "not found" would file the gap again
        if (!v.ok) fail(`jira: reading ${row.key} failed: ${v.stderr || v.stdout}`);

        return v.stdout.includes(phrase);
      });

      return hit ? { id: hit.key, title: hit.summary, url: base ? `${base}/browse/${hit.key}` : "" } : undefined;
    },
  };

  return provider;
}

export const jiraFactory: ProviderFactory = (config, cwd) => jiraProvider(config, cwd);
