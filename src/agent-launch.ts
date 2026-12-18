import { isJsonObject, isJsonString, type JsonValue } from "./json";

/** Extra environment and arguments a workspace's agent starts with. */
export type AgentLaunch = {
  env: Record<string, string>;
  args: string[];
};

const EMPTY_LAUNCH: AgentLaunch = { env: {}, args: [] };

/** Claude Code's Code Mode switch: `1` gives the agent only REPL and Poll, `0` its normal tools. */
export const CODE_MODE_ENV = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE";

/**
 * Env that turns Code Mode on for a Claude agent, unless `inherited` (the launching shell) or a launch layer already
 * sets it; `--no-code-mode` and `agent-launch.claude.env` put `0` in the launch layer, which wins.
 */
export const codeModeDefault = (inherited: Record<string, string | undefined> = process.env) => ({ [CODE_MODE_ENV]: inherited[CODE_MODE_ENV] || "1" });

const ENV_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** overbridge sets these itself; a launch setting may not, or the agent could bind to another workspace. */
const RESERVED_ENV_PREFIX = "OVERBRIDGE_";

/** Why `name` cannot be a launch env variable, or undefined when it can. */
export function envNameFault(name: string): string | undefined {
  if (!ENV_NAME_RE.test(name)) return "expected a name made of letters, digits and _, not starting with a digit";

  if (name.startsWith(RESERVED_ENV_PREFIX)) return `${RESERVED_ENV_PREFIX}* variables are set by overbridge`;

  return undefined;
}

/** Later layers win for env; args append in layer order. */
export const mergeLaunch = (...layers: readonly (AgentLaunch | undefined)[]): AgentLaunch =>
  layers.reduce<AgentLaunch>((acc, l) => (l ? { env: { ...acc.env, ...l.env }, args: [...acc.args, ...l.args] } : acc), EMPTY_LAUNCH);

/** The agent flag that picks its model; Claude Code and agy both take it. */
const MODEL_ARG = "--model";

const MODEL_PREFIX = `${MODEL_ARG}=`;

/** `args` split at the first `--`: the agent's flags, and the separator with what follows it (prompt text, never a flag). */
function splitFlags(args: readonly string[]): [string[], string[]] {
  const cut = args.indexOf("--");

  return cut < 0 ? [[...args], []] : [args.slice(0, cut), args.slice(cut)];
}

/** The model `l` sets, if any; the last setting wins. */
export function launchModel(l: AgentLaunch): string | undefined {
  const [flags] = splitFlags(l.args);

  return flags.flatMap((a, i) => (a === MODEL_ARG ? flags.slice(i + 1, i + 2) : a.startsWith(MODEL_PREFIX) ? [a.slice(MODEL_PREFIX.length)] : [])).at(-1);
}

/** `l` with its model set to `model`, or with no model when `model` is undefined; every other setting stays, and the model goes before any `--`. */
export function withModel(l: AgentLaunch, model: string | undefined): AgentLaunch {
  const [flags, tail] = splitFlags(l.args);
  const rest = flags.filter((a, i) => a !== MODEL_ARG && !a.startsWith(MODEL_PREFIX) && flags[i - 1] !== MODEL_ARG);

  return { env: l.env, args: [...rest, ...(model === undefined ? [] : [MODEL_ARG, model]), ...tail] };
}

/** The root config's launch layer under the workspace's own; a workspace model replaces the root's, so the agent never gets two. */
export function layerLaunch(root: AgentLaunch | undefined, ws: AgentLaunch | undefined): AgentLaunch {
  const base = root && ws && launchModel(ws) !== undefined ? withModel(root, undefined) : root;

  return mergeLaunch(base, ws);
}

/** Why `v` is not an `AgentLaunch` (stored in state), or undefined when it is one. */
export function launchFault(v: JsonValue | undefined): string | undefined {
  if (!isJsonObject(v)) return "expected a mapping with env and args";

  if (!isJsonObject(v.env) || !Object.entries(v.env).every(([k, val]) => envNameFault(k) === undefined && isJsonString(val))) return "env must map names to strings";

  if (!Array.isArray(v.args) || !v.args.every(isJsonString)) return "args must be a list of strings";

  return undefined;
}
