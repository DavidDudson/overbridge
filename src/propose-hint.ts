// What the guards say when an agent reaches for the root config.yml: propose the change, never edit it.
import { join } from "node:path";
import { realPath } from "./paths";

/** The proposal call every guard refusal about the root config.yml names. */
export const PROPOSE_CALL = "the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`)";

/** What a workspace agent does instead of editing the root config.yml. */
export const WORKSPACE_PROPOSE_HINT = `The root config.yml is the user's: propose the change with ${PROPOSE_CALL}, and the user applies it. A blocked command goes through \`overbridge request\` instead.`;

/** What the orchestrator does instead of editing the root config.yml. */
export const ORCHESTRATOR_PROPOSE_HINT =
  "To change the root config.yml (a guard rule, a default, any root-only block), do not edit it and do not ask the user to: " +
  `propose it with ${PROPOSE_CALL}, and the user applies it with \`overbridge guard apply <id>\`.`;

/** The root config.yml as the guards compare paths: resolved, so a symlinked file still matches. */
export const rootConfigOf = (root: string): string => realPath(join(realPath(root), "config.yml"));
