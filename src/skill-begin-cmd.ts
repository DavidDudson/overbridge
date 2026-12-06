import { configTarget } from "./commands";
import { extensionDirs, extensionFiles, renderExtensions } from "./ext";
import { currentWorkspace } from "./paths";
import { getConfigValue, loadConfigFile } from "./project-config";
import { requiredSkillProblems } from "./plugins";
import { type BeginDeps, beginSkill, type ClaimView, splitList } from "./skill-begin";
import { getWorkspace, readState } from "./state";
import { fail, isRecord, run } from "./util";

/** The real steps: the same reads `prereqs`, `whoami`, `status`, `ext` and `config get` do. */
export function realBeginDeps(): BeginDeps {
  return {
    prereqs: () => requiredSkillProblems(),
    workspace: () => currentWorkspace(),
    claims: (ws) =>
      Object.entries(getWorkspace(readState(), ws).repos).map(([repo, c]) => {
        const view: ClaimView = { repo, branch: c.branch ?? "" };

        if (c.pr) view.pr = c.pr;

        return view;
      }),
    ext: (skill, phase) => {
      const top = run(["git", "rev-parse", "--show-toplevel"]);

      return renderExtensions(extensionFiles(skill, phase, extensionDirs(top.ok && top.stdout ? top.stdout : undefined)));
    },
    config: (key) => {
      const { file, repo } = configTarget();
      const value = getConfigValue(loadConfigFile(file, repo), key);

      if (value === undefined) return undefined;

      return Array.isArray(value) || isRecord(value) ? JSON.stringify(value) : String(value);
    },
  };
}

/** `overbridge skill begin <skill> [--phase a,b] [--config k,...]`: one JSON line; a failed step is `ok:false` with exit 0. */
export function skillBeginCommand(skill: string | undefined, phases: string[], configKeys: string[], deps: BeginDeps = realBeginDeps()) {
  if (!skill) fail("usage: overbridge skill begin <skill> [--phase a,b] [--config key,...]");
  console.log(JSON.stringify(beginSkill(deps, { skill, phases: splitList(phases), configKeys: splitList(configKeys) })));
}
