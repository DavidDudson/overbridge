import { join } from "node:path";

/** Zero-comments mode is a marker file that scaffold writes; the hook (Rust) reads it, so it never loads config. */
export const zeroCommentsMarker = (meta: string, ws: string) => join(meta, "agent", `${ws}.zero-comments`);
