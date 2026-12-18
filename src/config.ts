import { existsSync, readFileSync } from "node:fs";
import { DEFAULT_LEADER, DEFAULT_LEADER_TEXT, type Leader, LEADER_OFF, parseLeader } from "./leader";
import { reposFile } from "./paths";
import { ownerRepo } from "./repo-slug";
import { fail, isNumber, isRecord, isString, type Json } from "./util";

export type RepoSpec = { name: string; url: string; defaultBranch?: string };

export function loadRepos(): Record<string, RepoSpec> {
  if (!existsSync(reposFile())) return {};

  const data = Bun.TOML.parse(readFileSync(reposFile(), "utf8"));
  const repos = isRecord(data) && isRecord(data.repos) ? data.repos : {};

  const specs = Object.entries(repos).map(([name, r]): [string, RepoSpec] => {
    if (!isRecord(r) || !isString(r.url) || !r.url) fail(`repos.toml: repos.${name} has no url`);

    return [name, { name, url: r.url, defaultBranch: isString(r.default_branch) ? r.default_branch : undefined }];
  });

  return Object.fromEntries(specs);
}

export const SIDEBAR_WIDTH = 60;
const SIDEBAR_WIDTH_RANGE = { min: 12, max: 200 } as const;

/** Columns of the tab sidebar: `[sidebar] width` in repos.toml, else the default. */
export function sidebarWidth(): number {
  const width = readSidebarSection().width;

  if (width === undefined) return SIDEBAR_WIDTH;
  const { min, max } = SIDEBAR_WIDTH_RANGE;

  if (!isNumber(width) || !Number.isInteger(width) || width < min || width > max) {
    fail(`repos.toml: sidebar.width must be an integer from ${min} to ${max}`);
  }

  return width;
}

export function getRepo(name: string): RepoSpec {
  return loadRepos()[name] ?? fail(`unknown repo '${name}'; register it with \`overbridge repo add ${name} <url>\``);
}

/** `[keys] leader` in repos.toml: the chord that presses a top panel button from any pane (`ctrl-space` by default); null for `off`. */
export function leaderKey(): Leader | null {
  const data = existsSync(reposFile()) ? Bun.TOML.parse(readFileSync(reposFile(), "utf8")) : {};
  const keys = isRecord(data) && isRecord(data.keys) ? data.keys : {};
  const text = keys.leader;

  if (text === undefined) return DEFAULT_LEADER;

  if (text === LEADER_OFF) return null;

  return (isString(text) ? parseLeader(text) : undefined) ?? fail(`repos.toml: keys.leader must be "off", or "ctrl-" or "alt-" and then "space" or a free letter (not ctrl-c, d, z, h, i, j, l, m or alt-w), such as "${DEFAULT_LEADER_TEXT}"`);
}

/** `[sidebar] motion` in repos.toml: `off` keeps every glyph still, `while-active` animates a card only while its agent works. */
export const Motion = { Off: "off", WhileActive: "while-active" } as const;

export type Motion = (typeof Motion)[keyof typeof Motion];

type SidebarSection = { width?: Json; motion?: Json; layout?: Json };

/** The `[sidebar]` table of repos.toml; empty when the file or table is missing. */
function readSidebarSection(): SidebarSection {
  if (!existsSync(reposFile())) return {};
  const data = Bun.TOML.parse(readFileSync(reposFile(), "utf8"));
  const sidebar = isRecord(data) ? data.sidebar : undefined;

  return isRecord(sidebar) ? sidebar : {};
}

/** Whether the tab sidebar animates: `[sidebar] motion` in repos.toml, else `while-active`. Read once when the pane starts. */
export function sidebarMotion(): Motion {
  const motion = readSidebarSection().motion;

  if (motion === undefined) return Motion.WhileActive;
  const modes = Object.values(Motion);

  return modes.find((m) => m === motion) ?? fail(`repos.toml: sidebar.motion must be one of ${modes.map((m) => `"${m}"`).join(", ")}`);
}

export const SIDEBAR_LAYOUTS = ["auto", "compact", "wide"] as const;

export type SidebarLayout = (typeof SIDEBAR_LAYOUTS)[number];

/** `[sidebar] layout` in repos.toml: `auto` (the default) picks compact for a narrow pane, the others force one. */
export function sidebarLayout(): SidebarLayout {
  const layout = readSidebarSection().layout;

  if (layout === undefined) return "auto";
  const known = SIDEBAR_LAYOUTS.find((l) => l === layout);

  return known ?? fail(`repos.toml: sidebar.layout must be one of ${SIDEBAR_LAYOUTS.join(", ")}`);
}

type GuiSection = { enabled?: Json; theme?: Json; default?: Json };

/** Whether `overbridge up` opens the GUI when `[gui] default` is not set. Stays false until `just gui-parity` passes (docs/gui/cutover.md). */
export const BUILTIN_GUI_DEFAULT = false;

/** The `[gui]` table of repos.toml; empty when the file or table is missing. */
function readGuiSection(): GuiSection {
  if (!existsSync(reposFile())) return {};
  const data = Bun.TOML.parse(readFileSync(reposFile(), "utf8"));

  return isRecord(data) && isRecord(data.gui) ? data.gui : {};
}

/** `[gui] theme` in repos.toml: a JSON file of token colours laid over the built-in Darcula theme; undefined for Darcula alone. */
export function guiTheme(): string | undefined {
  const theme = readGuiSection().theme;

  if (theme === undefined) return undefined;

  return isString(theme) && theme !== "" ? theme : fail("repos.toml: gui.theme must be the path of a JSON file");
}

/** `[gui] default` in repos.toml: whether a bare `overbridge up` opens the GUI instead of tmux (it also needs `enabled`). */
export function guiDefault(): boolean {
  const value = readGuiSection().default;

  if (value === undefined) return BUILTIN_GUI_DEFAULT;

  if (value === true || value === false) return value;

  return fail("repos.toml: gui.default must be true or false");
}

/** `[gui] enabled` in repos.toml: whether `overbridge gui` may open the native window. Off by default; tmux stays the interface until it is turned on. */
export function guiEnabled(): boolean {
  const enabled = readGuiSection().enabled;

  if (enabled === undefined) return false;

  if (enabled === true || enabled === false) return enabled;

  return fail("repos.toml: gui.enabled must be true or false");
}

/** GitHub `owner/name` of a registered repo, or undefined when it is not registered or not on GitHub. */
export function registeredSlug(name: string): string | undefined {
  try {
    return ownerRepo(getRepo(name).url);
  } catch {
    return undefined;
  }
}

/** The registered repo whose remote is GitHub `slug` (case-insensitive), if any. */
export function repoBySlug(slug: string): string | undefined {
  const want = slug.toLowerCase();

  try {
    return Object.keys(loadRepos()).find((name) => registeredSlug(name)?.toLowerCase() === want);
  } catch {
    return undefined;
  }
}
