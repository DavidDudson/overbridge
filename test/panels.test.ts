import { Finish } from "../src/finish";
import { withCard } from "./helpers/state-card";
import { describe, expect, test } from "bun:test";
import { AppStatus } from "../src/apps";
import type { AppSpec } from "../src/project-config";
import { type Entry, renderSidebar, Section } from "../src/sidebar";
import { ENTER_SCREEN, frame, LEAVE_SCREEN, textWidth } from "../src/term";
import { cell, layoutTop, paintTop, type TopApp, type TopSnapshot } from "../src/top";
import { Screen } from "./helpers/screen";

const entry = (tab: string, glyph: string, label = tab, section: Section = Section.Workspaces): Entry => ({ tab, section, glyph, label });
const withState = (e: Entry): Entry => (e.state ? withCard(e) : e);

describe("virtual screen", () => {
  test("addresses cells, clears, and tracks styles", () => {
    const s = new Screen(10, 3).write("\x1b[2;3Hab\x1b[7mcd\x1b[0me\x1b[1;1Hx");
    expect(s.line(0)).toBe("x");
    expect(s.line(1)).toBe("  abcde");
    expect(s.inverseText(1)).toBe("cd");
    s.write("\x1b[2J");
    expect(s.lines()).toEqual([]);
  });

  test("ignores mode switches and clips instead of wrapping", () => {
    const s = new Screen(4, 2).write(`${ENTER_SCREEN}\x1b[1;1Habcdefgh${LEAVE_SCREEN}`);
    expect(s.lines()).toEqual(["abcd"]);
  });
});

describe("sidebar on screen", () => {
  const list: Entry[] = [
    withState({ ...entry("ws1", "●", "12 Add dark mode"), state: "busy" }),
    withState({ ...entry("ws2", "?"), state: "waiting" }),
    entry("ws3", "·"),
    withState({ ...entry("ws4", "✔", "7 Fix the login redirect loop"), state: "done", finish: Finish.Stalled }),
  ];

  const draw = (current: number, offset: number, height: number, width: number, items = list) =>
    new Screen(width, height).write(frame(renderSidebar(items, current, { offset, height, width, limits: undefined, now: 0 }), height, width));

  test("a rounded frame with a padded two-line card per workspace; the current card is inverse", () => {
    const s = draw(1, 0, 16, 34);
    expect(s.line(0)).toMatch(/^╭─ Workspaces · 2 need you ─+╮$/);
    expect(s.line(1)).toMatch(/^│ ── 󰒓 Working ─+ │$/);
    expect(s.line(2)).toMatch(/^│ ⌥1 ● 12 Add dark mode +│$/);
    expect(s.line(3)).toMatch(/^│ +working +│$/);
    expect(s.line(5)).toMatch(/^│ ⌥2 \? ws2 +│$/);
    expect(s.line(6)).toMatch(/^│ +permission needed +│$/);
    expect(s.inverseRows()).toEqual([5, 6]);
    expect(s.line(15)).toMatch(/^╰─ \? keys ─+╯$/);
  });

  test("a stacked card shows its layers under the status line", () => {
    const items = [withState({ ...entry("ws1", "●", "12 Add dark mode"), state: "busy" as const, stacks: [{ prs: [11, 12, 13], current: 12 }] }), entry("ws2", "·")];
    const s = draw(0, 0, 16, 34, items);
    expect(s.line(3)).toMatch(/^│ +working +│$/);
    expect(s.line(4)).toMatch(/^│ +stack 11·\[12\]·13 +│$/);
    expect(s.line(6)).toMatch(/^│ ⌥2 /);
  });

  test("long labels wrap under their text inside the padding, never over the border", () => {
    const s = draw(3, 3, 20, 24);
    expect(s.line(2)).toBe("│ ⌥4 ✔ 7 Fix the login │");
    expect(s.line(3)).toBe("│      redirect loop   │");
    expect(s.line(4)).toMatch(/^│ +stopped · work… +│$/);

    for (let y = 0; y < 20; y++) expect(textWidth(s.line(y))).toBeLessThanOrEqual(24);
  });

  test("a scrolled window starts at the offset", () => {
    const s = draw(3, 2, 14, 30);
    expect(s.line(2)).toContain("⌥3 · ws3");
    expect(s.line(5)).toContain("⌥4 ✔");
  });

  test("a shorter list leaves no cards behind from a longer one", () => {
    const s = draw(0, 0, 16, 30);
    s.write(frame(renderSidebar(list.slice(0, 1), 0, { offset: 0, height: 16, width: 30, limits: undefined, now: 0 }), 16, 30));
    expect(s.lines().join("\n")).not.toContain("ws2");
  });
});

const spec = (id: string): AppSpec => ({ id, label: id, dir: ".", start: "x", ports: [], open: false, when: "always" });

const app = (id: string, status: AppStatus, port?: number): TopApp => {
  const view: TopApp = { repo: "r", spec: spec(id), repoDir: "/w/r", status, available: true };

  if (port !== undefined) view.port = port;

  return view;
};

const snap: TopSnapshot = {
  ws: "w1",
  dir: "/w/w1",
  headline: "12 Add dark mode",
  title: "Add dark mode",
  links: [{ label: "12", url: "u" }, { label: "PR #3", url: "u3" }],
  ide: "zed",
  apps: [app("web", AppStatus.Running, 3000), app("db", AppStatus.Stopped)],
  message: "refresh failed",
};

const draw = (width: number, cursor: number, height = 8) => {
  const f = layoutTop(snap, width, height);

  return { f, s: new Screen(width, height).write(paintTop(f, cursor)) };
};

describe("top panel on screen", () => {
  test("a frame titled with the task name, one row of buttons, the message in the bottom border", () => {
    const { f, s } = draw(160, 0, 3);
    expect(f.rows).toHaveLength(3);
    expect(s.line(0)).toMatch(/^╭─ Add dark mode ─+╮$/);
    expect(s.line(1)).toMatch(/^│ \[ 󰅍 12.*\] +│$/);
    expect(s.line(2)).toMatch(/^╰─ refresh failed ─+╯$/);
    expect(new Set(f.placed.map((p) => p.row))).toEqual(new Set([1]));
    expect(f.placed.map((p) => p.button.label)).toEqual(["󰅍 12", "󰅍 PR #3", "󰗠 web :3000", "󰝥 db", "󰏫 zed", "󰆍 terminal", "󰢪 diff"]);

    for (const p of f.placed) expect(s.line(1)).toContain(cell(p.button));
  });

  test("the cursor button is the only inverse text", () => {
    const { s } = draw(160, 2);
    expect(s.inverseRows()).toEqual([1]);
    expect(s.inverseText(1)).toBe("[ 󰗠 web :3000 · 1 ]");
  });

  test("the title is bold", () => {
    const { s } = draw(160, 0, 3);
    expect(s.cells[0]![3]!.bold).toBe(true);
    expect(s.cells[0]![0]!.bold).toBe(false);
  });

  test("a taller pane pads the frame so the bottom border sits on the last row", () => {
    const { s } = draw(160, 0, 6);
    expect(s.line(5)).toMatch(/^╰─ refresh failed ─+╯$/);
    expect(s.line(4)).toMatch(/^│ +│$/);
  });

  test("narrow panes wrap buttons inside the frame without clipping them", () => {
    const { f, s } = draw(24, 0, 20);
    const rows = s.lines();
    expect(rows[0]).toMatch(/^╭─ Add dark mode ─+╮$/);
    expect(rows.at(-1)).toMatch(/^╰─ refresh failed ─+╯$/);
    expect(rows.length).toBeGreaterThan(3);

    for (const p of f.placed) expect(s.line(p.row)).toContain(cell(p.button));
  });

  test("PR rows sit above a divider; the launchers draw under it", () => {
    const pr = { repo: "api", number: 7, title: "feat: x", draft: false, dir: "/w/w1/api", stack: [] };
    const f = layoutTop({ ...snap, links: [{ label: "PR #7", url: "u7", status: "mergeable", pr }] }, 140, 8);
    const s = new Screen(140, 8).write(paintTop(f, 0));
    expect(s.line(1)).toContain("api #7");
    expect(s.line(2)).toMatch(/^│ ── actions ─+ *│$/);
    expect(s.line(3)).toContain("web :3000");
    expect(s.line(3)).toContain("diff");
    expect(s.line(1)).not.toContain("diff");
  });

  test("a three-layer stack draws a numbered row per PR, bottom to top", () => {
    const stack = [11, 12, 13];

    const links = stack.map((n) => ({
      label: `PR #${n}`,
      url: `u${n}`,
      status: "mergeable" as const,
      pr: { repo: "api", number: n, title: "feat: x", draft: false, dir: "/w/w1/api", stack, layer: { n: stack.indexOf(n) + 1, of: 3 }, claimed: n === 12 },
    }));

    const f = layoutTop({ ...snap, links }, 140, 10);
    const s = new Screen(140, 10).write(paintTop(f, 0));
    expect(s.line(1)).toContain("api #11 1/3");
    expect(s.line(2)).toContain("api #12 2/3");
    expect(s.line(2)).toContain("Merge stack");
    expect(s.line(3)).toContain("api #13 3/3");
    expect(s.line(1)).not.toContain("Merge");
    expect(s.line(3)).not.toContain("Merge");
  });

  test("resizing is a redraw: wide to narrow to wide gives the same screen as drawing wide", () => {
    const wide = draw(80, 0).s.lines();
    const s = new Screen(80, 8);
    s.write(paintTop(layoutTop(snap, 24, 8), 0));
    s.write(paintTop(layoutTop(snap, 80, 8), 0));
    expect(s.lines()).toEqual(wide);
  });
});
