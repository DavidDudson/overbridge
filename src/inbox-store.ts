import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { appendEvent, EMPTY_INBOX, type InboxEvent, type InboxFile, isCategory, markRead, PRIORITY, unread, withoutOldRead } from "./inbox";
import { metaDir } from "./paths";
import { withLock, writeJsonAtomic } from "./progress-facts";
import { isNumber, isRecord, isString, type Json } from "./util";

const inboxDir = (meta: string = metaDir()): string => join(meta, "inbox");

const inboxPath = (ws: string, meta?: string): string => join(inboxDir(meta), `${ws}.json`);

function parseEvent(v: Json): InboxEvent[] {
  if (!isRecord(v) || !isString(v.id) || !isString(v.category) || !isCategory(v.category) || !isNumber(v.atMs) || !isString(v.summary)) {
    return [];
  }

  const event: InboxEvent = { id: v.id, category: v.category, priority: PRIORITY[v.category], atMs: v.atMs, summary: v.summary, body: isString(v.body) ? v.body : "" };

  if (isString(v.reportPath)) {
    event.reportPath = v.reportPath;
  }

  if (isNumber(v.readAtMs)) {
    event.readAtMs = v.readAtMs;
  }

  if (isNumber(v.attempts)) {
    event.attempts = v.attempts;
  }

  if (isNumber(v.retryAtMs)) {
    event.retryAtMs = v.retryAtMs;
  }

  if (isNumber(v.gaveUpAtMs)) {
    event.gaveUpAtMs = v.gaveUpAtMs;
  }

  return [event];
}

export function readInbox(ws: string, meta?: string): InboxFile {
  try {
    const raw: Json = JSON.parse(readFileSync(inboxPath(ws, meta), "utf8"));

    return isRecord(raw) && Array.isArray(raw.events) ? { events: raw.events.flatMap(parseEvent) } : EMPTY_INBOX;
  } catch {
    return EMPTY_INBOX;
  }
}

/** Apply `fn` under the workspace's lock; false when the lock was not got, so the caller keeps its work for the next try. */
export function updateInbox(ws: string, fn: (file: InboxFile) => InboxFile, meta?: string): boolean {
  mkdirSync(inboxDir(meta), { recursive: true });

  return withLock(`${inboxPath(ws, meta)}.lock`, () => {
    const next = fn(readInbox(ws, meta));

    if (next.events.length) {
      writeJsonAtomic(inboxPath(ws, meta), next);
    } else if (existsSync(inboxPath(ws, meta))) {
      rmSync(inboxPath(ws, meta), { force: true });
    }
  });
}

export const pushEvent = (ws: string, event: InboxEvent, meta?: string): boolean => updateInbox(ws, (f) => appendEvent(f, event), meta);

/** The unread events, most urgent first; they are marked read unless `peek`. */
export function takeUnread(ws: string, nowMs: number, peek: boolean, meta?: string): InboxEvent[] {
  const events = unread(readInbox(ws, meta));

  if (!peek && events.length) {
    updateInbox(ws, (f) => withoutOldRead(markRead(f, events.map((e) => e.id), nowMs), nowMs), meta);
  }

  return events;
}
