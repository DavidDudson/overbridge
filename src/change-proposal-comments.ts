/**
 * A proposed comment as a proposal: the one-hunk unified diff that inserts it, so the comment step of zero-comments mode goes through
 * the same review as every other change. Pure.
 */
import { insertComments, type Row } from "./comment-recommend";

const CONTEXT = 3;

const realLines = (source: string): string[] => {
  const lines = source.split("\n");

  if (source.endsWith("\n")) lines.pop();

  return lines;
};

/** The diff of `file` (its text is `source`) that adds `row`'s comment above its line. Throws what `insertComments` throws. */
export function commentPatch(source: string, file: string, row: Row): string {
  const after = realLines(insertComments(source, file, [row]));
  const before = realLines(source);
  const at = row.line - 1;
  const lead = before.slice(Math.max(0, at - CONTEXT), at);
  const trail = before.slice(at, at + CONTEXT);
  const start = at - lead.length + 1;
  const count = lead.length + trail.length;
  const lastIncluded = !source.endsWith("\n") && at + trail.length >= before.length;

  const body = [...lead.map((l) => ` ${l}`), `+${after[at]!}`, ...trail.map((l) => ` ${l}`)];

  if (lastIncluded) body.push("\\ No newline at end of file");

  return [`--- a/${file}`, `+++ b/${file}`, `@@ -${count === 0 ? 0 : start},${count} +${start},${count + 1} @@`, ...body, ""].join("\n");
}
