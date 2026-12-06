import { readFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { currentBranch } from "./git";
import { closeItem, CloseMode, type CloseRequest } from "./item-close";
import { providerFor } from "./pm";
import { createTechDebtItem, type NewItem, type Provider } from "./pm/provider";
import { loadRepoConfig, type ProjectManagement } from "./project-config";
import { fail, run } from "./util";

export const ITEM_USAGE = `usage: overbridge item <action>
  view <id>                         {id,title,url} as JSON
  from-branch [branch]              the item id a branch names, or null (default: current branch)
  branch <id> [--title t]           a branch name for the item
  brief <id> [--fresh]              item, comments, lineage, PRs, claim and branch, as one JSON document
  assigned                          open items assigned to me, as JSON
  create --title t (--body b | --body-file f|-) [--label l]... [--parent id] [--tech-debt]
  edit <id> (--body b | --body-file f|-)
  close <id> (--done | --partial) [--gap text | --gap-file f|-]
                                    close it (--done) or comment (--partial), file the gap under the same parent;
                                    prints {ok,...} as JSON, or {ok:false,step,done,next} and exits 1; safe to rerun`;

/** A close that stopped part way: its message is the JSON to print, and the command exits 1. */
export class ItemCloseFailed extends Error {}

const readText = (file: string): string => readFileSync(file === "-" ? 0 : file, "utf8");

const body = (values: { body?: string; "body-file"?: string }): string => {
  if (values.body !== undefined) return values.body;
  const file = values["body-file"];

  if (file === undefined) fail("pass --body or --body-file (use - for stdin)");

  return readText(file);
};

/**
 * Run one `item` action against `provider` and return what to print (undefined for none).
 * `branch` is the current branch, used when `from-branch` gets no argument.
 */
export function runItem(provider: Provider, pm: ProjectManagement, argv: string[], branch: () => string): string | undefined {
  const [action, ...rest] = argv;
  const json = <T>(v: T) => JSON.stringify(v);

  const { values, positionals } = parseArgs({
    args: rest,
    allowPositionals: true,
    strict: true,
    options: {
      title: { type: "string" },
      body: { type: "string" },
      "body-file": { type: "string" },
      label: { type: "string", multiple: true },
      parent: { type: "string" },
      "tech-debt": { type: "boolean" },
      done: { type: "boolean" },
      partial: { type: "boolean" },
      gap: { type: "string" },
      "gap-file": { type: "string" },
    },
  });

  const id = positionals[0];
  const needId = (): string => id ?? fail(`overbridge item ${action}: an item id is required`);

  switch (action) {
    case "view": {
      const title = provider.title(needId());

      if (title === undefined) fail(`${needId()}: not found`);

      return json({ id: needId(), title, url: provider.link(needId()) });
    }

    case "from-branch": {
      // A branch that names no item is an answer, not an error: print null and exit 0.
      return provider.idFromBranch(id ?? branch()) || "null";
    }

    case "branch": {
      const title = values.title ?? provider.title(needId());

      if (title === undefined) fail(`${needId()}: not found; pass --title`);

      return provider.branchName({ id: needId(), title });
    }

    case "assigned":
      return json(provider.assigned());
    case "create": {
      if (!values.title) fail("overbridge item create: --title is required");
      const item: NewItem = { title: values.title, body: body(values), labels: values.label ?? [] };

      if (values.parent) item.parent = values.parent;

      return json(values["tech-debt"] ? createTechDebtItem(provider, pm.techDebt, item) : provider.createItem(item));
    }

    case "edit":
      provider.updateItemBody(needId(), body(values));

      return;
    case "close": {
      if (!values.done === !values.partial) fail("overbridge item close: pass exactly one of --done or --partial");

      if (values.gap !== undefined && values["gap-file"] !== undefined) fail("overbridge item close: pass --gap or --gap-file, not both");

      const request: CloseRequest = { id: needId(), mode: values.done ? CloseMode.Done : CloseMode.Partial };

      if (values.gap !== undefined) {
        request.gap = values.gap;
      } else if (values["gap-file"] !== undefined) {
        request.gap = readText(values["gap-file"]);
        request.gapViaStdin = values["gap-file"] === "-";
      }

      if (request.gap !== undefined && !request.gap.trim()) fail("overbridge item close: the gap is empty; leave --gap out to file none");

      const result = closeItem(provider, request);

      if (!result.ok) throw new ItemCloseFailed(json(result));

      return json(result);
    }

    default:
      return fail(ITEM_USAGE);
  }
}

/** `overbridge item ...` for the repo in the current directory. */
export async function item(argv: string[]): Promise<number> {
  if (argv[0] === "brief") {
    const { itemBrief } = await import("./item-brief-run");

    return itemBrief(argv.slice(1));
  }

  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || process.cwd();
  const pm = loadRepoConfig(dir).projectManagement;

  if (!pm) fail(`${dir}: no project-management in overbridge.yml (see 'overbridge config show')`);

  try {
    const out = runItem(providerFor(pm, dir), pm, argv, () => currentBranch(dir) ?? "");

    if (out !== undefined) console.log(out);

    return 0;
  } catch (e) {
    if (!(e instanceof ItemCloseFailed)) throw e;
    console.log(e.message);

    return 1;
  }
}
