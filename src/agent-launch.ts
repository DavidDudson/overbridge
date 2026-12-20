import { isJsonObject, isJsonString, type JsonValue } from "./json";

/** Extra environment and arguments a workspace's agent starts with. */
export type AgentLaunch = {
  env: Record<string, string>;
  args: string[];
};

const ENV_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** overbridge sets these itself; a launch setting may not, or the agent could bind to another workspace. */
const RESERVED_ENV_PREFIX = "OVERBRIDGE_";

/** Why `name` cannot be a launch env variable, or undefined when it can. */
function envNameFault(name: string): string | undefined {
  if (!ENV_NAME_RE.test(name)) return "expected a name made of letters, digits and _, not starting with a digit";

  if (name.startsWith(RESERVED_ENV_PREFIX)) return `${RESERVED_ENV_PREFIX}* variables are set by overbridge`;

  return undefined;
}

/** Why `v` is not an `AgentLaunch` (stored in state), or undefined when it is one. */
export function launchFault(v: JsonValue | undefined): string | undefined {
  if (!isJsonObject(v)) return "expected a mapping with env and args";

  if (!isJsonObject(v.env) || !Object.entries(v.env).every(([k, val]) => envNameFault(k) === undefined && isJsonString(val))) return "env must map names to strings";

  if (!Array.isArray(v.args) || !v.args.every(isJsonString)) return "args must be a list of strings";

  return undefined;
}
