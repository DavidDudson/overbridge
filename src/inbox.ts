/** The workspace inbox: events pushed to a workspace, read by its agent after a turn. Pure over its file; `inbox-store.ts` does the I/O. */

/** What an event is about. The order of `PRIORITY` is the order an agent should act in. */
export const InboxCategory = {
  Conflict: "conflict",
  CiFailure: "ci-failure",
  ReviewFeedback: "review-feedback",
  CheckResult: "check-result",
  NextStack: "next-stack",
  Info: "info",
} as const;

export type InboxCategory = (typeof InboxCategory)[keyof typeof InboxCategory];

/** Lower acts first: a conflict or red CI blocks everything built on top of the branch, so it comes before building the next layer. */
export const PRIORITY: Record<InboxCategory, number> = {
  [InboxCategory.Conflict]: 0,
  [InboxCategory.CiFailure]: 1,
  [InboxCategory.ReviewFeedback]: 2,
  [InboxCategory.CheckResult]: 3,
  [InboxCategory.NextStack]: 5,
  [InboxCategory.Info]: 6,
};

export interface InboxEvent {
  /** Unique per subject: appending an id already present changes nothing, so a retried producer never duplicates. */
  id: string;
  category: InboxCategory;
  priority: number;
  atMs: number;
  /** One line for a task list. */
  summary: string;
  /** Detail, such as a failure tail; may be empty. */
  body: string;
  /** A file holding the full output, when there is one. */
  reportPath?: string | undefined;
  readAtMs?: number | undefined;
  /** Typed deliveries that were refused, kept on disk so a new process continues the backoff. */
  attempts?: number | undefined;
  retryAtMs?: number | undefined;
  /** The typed delivery stopped after too many refusals; the event stays unread for the inbox read. */
  gaveUpAtMs?: number | undefined;
}

export interface InboxFile {
  events: InboxEvent[];
}

export const EMPTY_INBOX: InboxFile = { events: [] };

/** Read events are kept this long, so a repeated read can still show them with `--all`. */
export const READ_KEPT_MS = 24 * 60 * 60_000;

interface NewEvent {
  id: string;
  category: InboxCategory;
  atMs: number;
  summary: string;
  body?: string | undefined;
  reportPath?: string | undefined;
}

export const isCategory = (v: string): v is InboxCategory => Object.values(InboxCategory).some((c) => c === v);

export function eventOf(n: NewEvent): InboxEvent {
  const event: InboxEvent = { id: n.id, category: n.category, priority: PRIORITY[n.category], atMs: n.atMs, summary: n.summary, body: n.body ?? "" };

  if (n.reportPath !== undefined) {
    event.reportPath = n.reportPath;
  }

  return event;
}

export function appendEvent(file: InboxFile, event: InboxEvent): InboxFile {
  return file.events.some((e) => e.id === event.id) ? file : { events: [...file.events, event] };
}

const byUrgency = (a: InboxEvent, b: InboxEvent): number => a.priority - b.priority || a.atMs - b.atMs;

/** What the agent has not read, most urgent first, then oldest first. */
export const unread = (file: InboxFile): InboxEvent[] => file.events.filter((e) => e.readAtMs === undefined).sort(byUrgency);

export const markRead = (file: InboxFile, ids: readonly string[], nowMs: number): InboxFile => ({
  events: file.events.map((e) => (ids.includes(e.id) && e.readAtMs === undefined ? { ...e, readAtMs: nowMs } : e)),
});

export const withoutOldRead = (file: InboxFile, nowMs: number): InboxFile => ({
  events: file.events.filter((e) => e.readAtMs === undefined || nowMs - e.readAtMs < READ_KEPT_MS),
});

export const patchEvent = (file: InboxFile, id: string, patch: Partial<InboxEvent>): InboxFile => ({
  events: file.events.map((e) => (e.id === id ? { ...e, ...patch } : e)),
});

export function renderEvents(events: readonly InboxEvent[]): string {
  return events
    .map((e) => {
      const body = e.body.trim() ? `\n${e.body.trimEnd()}` : "";
      const report = e.reportPath ? `\nfull output: ${e.reportPath}` : "";

      return `[${e.category}] ${e.summary}${body}${report}`;
    })
    .join("\n\n");
}
