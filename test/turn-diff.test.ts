import { describe, expect, test } from "bun:test";
import { tmuxConf } from "../src/tmux-layout";

describe("tmux wheel", () => {
  test("the wheel goes to the app when it wants the mouse, else arrows for an alternate screen, else copy mode", () => {
    const conf = tmuxConf(["overbridge"]);
    expect(conf).toContain("bind -n WheelUpPane");
    expect(conf).toContain("bind -n WheelDownPane");
    expect(conf).toContain("mouse_any_flag");
    expect(conf).toContain("alternate_on");
  });
});
