import { isJsonObject, objectField, parseJson, stringField, type JsonObject, type JsonValue } from "./json";
import { failingChecks, type CheckContext, type MainBreak } from "./nudge";

/**
 * Main-wide CI breakage: the checks red on a repo's default branch, read for every repo in one GraphQL call (about a
 * point), never per PR. A check red there is red on every PR, so the watch tells one workspace to fix it, not all of them.
 */

const SLUG_RE = /^[\w.-]+\/[\w.-]+$/;

const alias = (i: number) => `r${i}`;

/** The query for the default branch's latest checks of each of `slugs`; a slug that is not `owner/name` is left out. */
export function mainRedQuery(slugs: readonly string[]): string {
  const valid = slugs.filter((s) => SLUG_RE.test(s));

  const repos = valid.map((s, i) => {
      const [owner = "", name = ""] = s.split("/");

      return `${alias(i)}:repository(owner:"${owner}",name:"${name}"){defaultBranchRef{name target{...on Commit{oid statusCheckRollup{contexts(first:100){nodes{__typename ...on CheckRun{name status conclusion} ...on StatusContext{context state}}}}}}}}`;
    });

  return `query{${repos.join(" ")}}`;
}

const contextOf = (n: JsonObject): CheckContext => {
  const out: CheckContext = {};

  for (const key of ["name", "context", "status", "conclusion", "state"] as const) {
    const v = stringField(n, key);

    if (v !== undefined) out[key] = v;
  }

  return out;
};

/** The red checks of each repo in a reply; a repo the reply does not show (no access, no default branch) is absent. */
export function parseMainRed(out: string, slugs: readonly string[]): Map<string, MainBreak> {
  let body: JsonValue;

  try {
    body = parseJson(out);
  } catch {
    throw new Error("GitHub reply was not JSON");
  }

  const data = isJsonObject(body) ? objectField(body, "data") : undefined;

  if (!data) throw new Error("GitHub reply had no data");
  const result = new Map<string, MainBreak>();

  slugs
    .filter((s) => SLUG_RE.test(s))
    .forEach((slug, i) => {
      const ref = objectField(objectField(data, alias(i)) ?? {}, "defaultBranchRef");
      const branch = ref ? stringField(ref, "name") : undefined;
      const target = ref ? objectField(ref, "target") : undefined;
      const rollup = target ? objectField(target, "statusCheckRollup") : undefined;
      const contexts = rollup ? objectField(rollup, "contexts") : undefined;
      const nodes = Array.isArray(contexts?.nodes) ? contexts.nodes.filter(isJsonObject) : [];

      if (branch && rollup) result.set(slug, { branch, failing: failingChecks(nodes.map(contextOf)) });
    });

  return result;
}

/** What one read gives back, and the runner that makes it (injected so tests never call `gh`). */
export type GhRunner = (cmd: string[]) => { ok: boolean; stdout: string; stderr: string };

/** The red checks of each of `slugs`' default branches; empty when GitHub could not be read, so nothing is claimed red. */
export function readMainRed(slugs: readonly string[], run: GhRunner): Map<string, MainBreak> {
  const wanted = [...new Set(slugs)].filter((s) => SLUG_RE.test(s));

  if (!wanted.length) return new Map();
  const r = run(["gh", "api", "graphql", "-f", `query=${mainRedQuery(wanted)}`]);

  // gh exits 1 when one repo errors yet still prints the others
  try {
    return parseMainRed(r.stdout, wanted);
  } catch {
    return new Map();
  }
}
