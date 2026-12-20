import { readFileSync } from "node:fs";
import { join } from "node:path";
import { bundleFile, type PrContext, readBundle } from "./pr-context";

/** The real reads behind `PrContextStore` (the server's and the no-server fallback's). */

/** Where the bundles are kept. */
export const contextDir = (meta: string): string => join(meta, "pr-context");

const fileOf = (meta: string, slug: string, pr: number): string => join(contextDir(meta), bundleFile(slug, pr));

/** A stored bundle of `slug#pr`; a file of another PR (two repos can share a name prefix) or another shape reads as none. */
export function readStored(meta: string, slug: string, pr: number): PrContext | undefined {
  try {
    const b = readBundle(readFileSync(fileOf(meta, slug, pr), "utf8"));

    return b?.slug === slug && b.pr === pr ? b : undefined;
  } catch {
    return undefined;
  }
}
