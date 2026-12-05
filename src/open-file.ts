/**
 * `overbridge open-file <path> --editor|--web`: the links a reply shows for a file, from the 👁 row of the compact-work mod.
 * The editor link is `zed://file<abs>`; the web link is the file at the checkout's HEAD on GitHub.
 */
import { dirname, relative, resolve } from "node:path";
import { openBrowser } from "./apps";
import { ownerRepo } from "./repo-slug";
import { run } from "./util";

export const editorLink = (abs: string): string => `zed://file${abs.split("/").map(encodeURIComponent).join("/")}`;

/** The file at `sha` on GitHub; `relPath` is from the repo root. */
export const webLink = (slug: string, sha: string, relPath: string): string =>
  `https://github.com/${slug}/blob/${sha}/${relPath.split("/").map(encodeURIComponent).join("/")}`;

const gitOut = (dir: string, ...args: string[]): string | undefined => {
  const r = run(["git", "-C", dir, ...args]);

  return r.ok ? r.stdout.trim() : undefined;
};

/** The web link for `abs`, or undefined when it is not in a GitHub checkout. */
export function webLinkOf(abs: string): string | undefined {
  const dir = dirname(abs);
  const root = gitOut(dir, "rev-parse", "--show-toplevel");
  const sha = gitOut(dir, "rev-parse", "HEAD");
  const slug = ownerRepo(gitOut(dir, "remote", "get-url", "origin") ?? "");

  return root && sha && slug ? webLink(slug, sha, relative(root, abs)) : undefined;
}

/** Opens `path`; an error message when there is nowhere to open it. */
export function openFile(path: string, via: "editor" | "web"): string | undefined {
  const abs = resolve(path);

  if (via === "editor") {
    openBrowser(editorLink(abs));

    return undefined;
  }

  const url = webLinkOf(abs);

  if (!url) return `${abs} is not in a GitHub checkout`;

  openBrowser(url);

  return undefined;
}
