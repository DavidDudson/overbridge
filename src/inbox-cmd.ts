import { parseArgs } from "node:util";
import { eventOf, isCategory, InboxCategory, PRIORITY, renderEvents, unread } from "./inbox";
import { pushEvent, readInbox, takeUnread } from "./inbox-store";

const CATEGORIES = Object.values(InboxCategory);

const INBOX_USAGE = `usage: overbridge inbox read [--peek] [--json] [--ws name]
       overbridge inbox push --category <${CATEGORIES.join("|")}> --summary <text> [--body <text>] [--id <id>] [--ws name]`;

const OPTIONS = { peek: { type: "boolean" }, json: { type: "boolean" }, category: { type: "string" }, summary: { type: "string" }, body: { type: "string" }, id: { type: "string" }, ws: { type: "string" } } as const;

const parse = (args: string[]) => {
  try {
    return parseArgs({ args, options: OPTIONS, allowPositionals: false }).values;
  } catch {
    return undefined;
  }
};

interface InboxOut {
  lines: string[];
  error?: string;
}

/** `overbridge inbox read|push`: the lines to print, or an error message to fail with. `wsOf` resolves `--ws` to the workspace. */
export function inboxCommand(args: readonly string[], wsOf: (name: string | undefined) => string, nowMs: number = Date.now()): InboxOut {
  const [sub, ...rest] = args;
  const values = parse(rest);

  if (!values || (sub !== "read" && sub !== "push")) {
    return { lines: [], error: INBOX_USAGE };
  }

  const ws = wsOf(values.ws);

  if (sub === "read") {
    const events = values.peek ? unread(readInbox(ws)) : takeUnread(ws, nowMs, false);

    return { lines: values.json ? [JSON.stringify(events)] : [events.length ? renderEvents(events) : "inbox: nothing unread"] };
  }

  const { category, summary } = values;

  if (!category || !isCategory(category) || !summary) {
    return { lines: [], error: INBOX_USAGE };
  }

  if (!pushEvent(ws, eventOf({ id: values.id ?? `${category}:${nowMs}`, category, atMs: nowMs, summary, body: values.body }))) {
    return { lines: [], error: "the inbox is locked; try again" };
  }

  return { lines: [`inbox: pushed ${category} (priority ${PRIORITY[category]}) to ${ws}`] };
}
