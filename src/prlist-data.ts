import { join } from "node:path";
import { metaDir } from "./paths";

/** The PR list caches with no pane code, so the silence scan can read them without importing the panes. */

/** The two PR lists in the orchestration tabs: PRs you opened, and PRs waiting for your review. */
export type PrListKind = "prs" | "reviews";

export const prListPath = (kind: PrListKind) => join(metaDir(), `prlist-${kind}.json`);
