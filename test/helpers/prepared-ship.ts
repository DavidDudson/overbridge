import type { PreparedShip } from "../../src/ship-prepare";

/** A `ship prepare` answer for a claimed, clean, owned branch with one commit and no PR. */
export const prepared = (over: Partial<PreparedShip> = {}): PreparedShip => ({
  repo: "app",
  branch: "feat/x",
  detached: false,
  onDefault: false,
  defaultBranch: "main",
  claimed: true,
  stack: null,
  stackBase: null,
  permission: "ADMIN",
  own: true,
  item: null,
  ahead: [{ sha: "abc", subject: "feat: x" }],
  dirty: false,
  pr: null,
  reviewShipPr: true,
  zeroComments: false,
  watch: true,
  errors: [],
  ...over,
});
