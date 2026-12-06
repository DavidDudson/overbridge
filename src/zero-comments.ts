/**
 * Zero-comments mode: the agent writes no new comments and makes no README or docs edits while it works, so the diff
 * a reviewer (or the mob-review panel) sees has no comment noise. A light sprinkle is recommended at the end, and
 * applied only when the user accepts (a later slice; see the work item). Pure: no imports.
 */

/** The mode for a workspace: its own setting (`start --zero-comments` or `--no-zero-comments`) wins over the repo's `agent.zero-comments`. */
export const zeroCommentsOf = (workspace: { zeroComments?: boolean } | undefined, repoDefault: boolean): boolean => workspace?.zeroComments ?? repoDefault;

/** A workspace holding several repos is in the mode when its own setting says so, else when any of its repos is. */
export const zeroCommentsForRepos = (workspace: { zeroComments?: boolean } | undefined, repoDefaults: readonly boolean[]): boolean => zeroCommentsOf(workspace, repoDefaults.some(Boolean));

/** What the generated `CLAUDE.md` (and agy's `AGENTS.md`) says while the mode is on; empty when it is off. */
export const zeroCommentsSection = (on: boolean): string =>
  on
    ? `
## Zero-comments mode

This workspace is in zero-comments mode. While you work:

- Add no comments: no \`//\`, \`#\`, block, \`<!-- -->\` or doc comments, and no commented-out code.
- Make no README or docs edits, and no doc-comment changes.
- Leave existing comments alone, unless the code they describe is deleted.
- Generated files and licence headers are exempt.

\`overbridge ship prepare\` prints \`"zeroComments": true\` while the mode is on. Do not offer to add comments yourself: the
end-of-work recommendation step proposes a few that follow the repo's commenting conventions, and applies them only if the user accepts.
`
    : "";
