/** The PRs one workspace holds, stack layers included. */
export interface TriageClaim {
  ws: string;
  slug: string;
  prs: ReadonlySet<number>;
  iceboxed: boolean;
  /** Its agent is at rest: a duplicate that is idle holds a PR for nothing. */
  idle?: boolean;
  /** A watch entry names this workspace as its PR's own. */
  watched?: boolean;
}
