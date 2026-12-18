import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { bundleFile, isPrContext, type PrContext, readBundle } from "./pr-context";
import { type ContextReply } from "./pr-context-store";
import { isJsonObject, isJsonString, parseJson } from "./json";

/** The real reads behind `PrContextStore` (the server's and the no-server fallback's) and the client of `GET /pr-context`. */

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

/** The PR numbers of `slug` that have a stored bundle. */
export function listStored(meta: string, slug: string): number[] {
  const prefix = slug.replace("/", "-") + "-";

  try {
    return readdirSync(contextDir(meta)).flatMap((f) => {
      const n = f.startsWith(prefix) && f.endsWith(".json") ? Number(f.slice(prefix.length, -5)) : Number.NaN;

      return Number.isInteger(n) && n > 0 && readStored(meta, slug, n) ? [n] : [];
    });
  } catch {
    return [];
  }
}

/** Whether a parsed body is a `ContextReply`: the server wrote it, so the verdict and what each verdict carries are what is checked. */
const isContextReply = (v: unknown): v is ContextReply => isJsonObject(v) && (v.ok === true ? isPrContext(v.bundle) : v.ok === false && isJsonString(v.reason));

/** The body of `GET /pr-context`, or undefined when it is not a reply. */
export function parseReply(body: string): ContextReply | undefined {
  try {
    const v = parseJson(body);

    return isContextReply(v) ? v : undefined;
  } catch {
    return undefined;
  }
}
