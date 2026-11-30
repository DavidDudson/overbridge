import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { packageRoot } from "./paths";
import { formatProblem, lintSkills } from "./skills-lint";
import { OverbridgeError } from "./util";

const USAGE = "usage: overbridge skills lint [<plugin dir>...]   (default: the installed plugin and plugin-review)";

/** Every `.md` file under `dir/skills`, by path relative to `base`. */
function readSkills(base: string, dir: string): Map<string, string> {
  const files = new Map<string, string>();

  const walk = (d: string) => {
    for (const entry of readdirSync(d, { withFileTypes: true })) {
      const path = join(d, entry.name);

      if (entry.isDirectory()) walk(path);
      else if (entry.name.endsWith(".md")) files.set(relative(base, path).split("\\").join("/"), readFileSync(path, "utf8"));
    }
  };

  if (existsSync(join(dir, "skills"))) walk(join(dir, "skills"));

  return files;
}

/** `overbridge skills lint`: prints each problem as `file:line: message`; exit 1 when there is one. */
export function skillsCommand(args: string[]): number {
  const [sub, ...dirs] = args;

  if (sub !== "lint") throw new OverbridgeError(USAGE);
  const root = packageRoot();
  const plugins = dirs.length > 0 ? dirs : [join(root, "plugin"), join(root, "plugin-review")];
  const files = new Map<string, string>();

  for (const p of plugins) {
    if (!existsSync(p)) throw new OverbridgeError(`no such folder: ${p}`);

    for (const [path, text] of readSkills(p, p)) files.set(`${relative(process.cwd(), p) || p}/${path}`.split("\\").join("/"), text);
  }

  const builtIn = join(root, "plugin-review", "skills");
  const knownPersonas = new Set(existsSync(builtIn) ? readdirSync(builtIn).filter((d) => d.startsWith("persona-")) : []);
  const problems = lintSkills({ files, exists: (path) => existsSync(path), knownPersonas });

  for (const p of problems) console.log(formatProblem(p));
  console.log(problems.length === 0 ? `skills lint: ${files.size} files clean` : `skills lint: ${problems.length} problem${problems.length === 1 ? "" : "s"}`);

  return problems.length === 0 ? 0 : 1;
}
