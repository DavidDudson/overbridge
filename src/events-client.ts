import { request } from "node:http";
import { isJsonObject, parseJson, stringField } from "./json";
import { clientHeaders, serverDisabled, socketPath } from "./server-net";

/**
 * The pane side of `GET /events`. A pane keeps every poll and file watch it has; this only makes it redraw sooner while the
 * server is up, and lets a hidden pane stop polling. Node builtins plus `server-net.ts` and `version.ts`.
 */

/** No byte (a heartbeat counts) for this long and the server is taken as hung: drop the stream and reconnect. */
const STALE_STREAM_MS = 45_000;
const RECONNECT_MIN_MS = 1_000;
const RECONNECT_MAX_MS = 30_000;

interface SseFrame {
  event: string;
  data: string;
  id?: number;
}

interface SseParse {
  frames: SseFrame[];
  rest: string;
}

/** Split `buffer` into complete SSE frames (blank-line terminated) and the unfinished rest. Comment lines are skipped. */
function parseSse(buffer: string): SseParse {
  const parts = buffer.replace(/\r\n/g, "\n").split("\n\n");
  const rest = parts.pop() ?? "";

  const frames = parts.flatMap((part) => {
    let event = "message";
    let id: number | undefined;
    const data: string[] = [];

    for (const line of part.split("\n")) {
      if (line.startsWith("event:")) event = line.slice(6).trim();
      else if (line.startsWith("id:")) id = line.slice(3).trim() === "" ? undefined : Number(line.slice(3));
      else if (line.startsWith("data:")) data.push(line.slice(5).trimStart());
    }

    const frameId = Number.isSafeInteger(id) ? id : undefined;

    return data.length ? [{ event, data: data.join("\n"), id: frameId }] : [];
  });

  return { frames, rest };
}

/** What a frame asks of a pane: read one view again, or every view (a new client, or changes the daemon no longer holds). */
export type FeedUpdate = { kind: "changed"; key: string } | { kind: "reload" };

/** The resume position of one pane: the last seq seen, set aside after a resync until its snapshot arrives. */
export class Feed {
  private last: number | undefined;
  private awaitingSnapshot = false;

  /** The `Last-Event-ID` to send; none after a `resync` whose snapshot was lost with the connection. */
  resumeId(): number | undefined {
    return this.awaitingSnapshot ? undefined : this.last;
  }

  apply(frame: SseFrame): FeedUpdate | undefined {
    const payload = this.payload(frame.data);

    if (payload === undefined) return undefined;

    const seq = numberField(payload, "seq");

    switch (frame.event) {
      case "changed": {
        const key = stringField(payload, "key");
        const seen = seq ?? frame.id;

        if (key === undefined || (seen !== undefined && this.last !== undefined && seen <= this.last)) return undefined;

        this.last = seen ?? this.last;

        return { kind: "changed", key };
      }
      case "resync":
        if (seq !== undefined) this.last = seq;
        this.awaitingSnapshot = true;

        return undefined;
      case "snapshot":
        if (seq === undefined) return undefined;

        this.last = seq;
        this.awaitingSnapshot = false;

        return { kind: "reload" };
      default:
        return undefined;
    }
  }

  private payload(data: string) {
    try {
      const parsed = parseJson(data);

      return isJsonObject(parsed) ? parsed : undefined;
    } catch {
      return undefined;
    }
  }
}

function numberField(object: Record<string, unknown>, name: string): number | undefined {
  const value = object[name];

  return typeof value === "number" && Number.isSafeInteger(value) ? value : undefined;
}

/** The request headers with `last-event-id` when `feed` can resume. */
export function resumeHeaders(feed: Feed, headers: Record<string, string>): Record<string, string> {
  const id = feed.resumeId();

  return id === undefined ? headers : { ...headers, "last-event-id": String(id) };
}

export interface Subscription {
  stop: () => void;
  /** Whether a stream is open right now; a pane polls as it always did when this is false. */
  live: () => boolean;
}

export interface SubscribeOptions {
  onChange: (key: string) => void;
  /** Every view may have changed: a snapshot arrived, so the pane reads again. A resumed stream sends none. */
  onReload?: () => void;
  /** Called when the stream opens (true) or drops (false), so a pane can catch up after a gap. */
  onConnection?: (live: boolean) => void;
  sock?: string;
  staleMs?: number;
  reconnectMinMs?: number;
}

/** Open the event stream and keep it open, reconnecting with backoff. Does nothing when the server is disabled. */
export function subscribeEvents(o: SubscribeOptions): Subscription {
  let live = false;
  let stopped = false;
  let current: { destroy: () => void } | undefined;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let backoff = o.reconnectMinMs ?? RECONNECT_MIN_MS;
  const feed = new Feed();

  const setLive = (v: boolean) => {
    if (live === v) return;
    live = v;
    o.onConnection?.(v);
  };

  function connect() {
    if (stopped || serverDisabled()) return;
    let buffer = "";
    let watchdog: ReturnType<typeof setTimeout> | undefined;
    let closed = false;

    const closeUp = () => {
      if (closed) return;
      closed = true;
      clearTimeout(watchdog);
      setLive(false);

      if (stopped) return;
      retry = setTimeout(connect, backoff);
      backoff = Math.min(backoff * 2, RECONNECT_MAX_MS);
    };

    try {
      const req = request(
        { socketPath: o.sock ?? socketPath(), method: "GET", path: "/events", agent: false, headers: resumeHeaders(feed, { ...clientHeaders(), accept: "text/event-stream" }) },
        (res) => {
          if (res.statusCode !== 200) {
            res.resume();
            req.destroy();

            return closeUp();
          }

          backoff = o.reconnectMinMs ?? RECONNECT_MIN_MS;

          const arm = () => {
            clearTimeout(watchdog);
            watchdog = setTimeout(() => req.destroy(), o.staleMs ?? STALE_STREAM_MS);
          };

          arm();
          setLive(true);
          res.setEncoding("utf8");
          res.on("data", (chunk: string) => {
            arm();
            const parsed = parseSse(buffer + chunk);
            buffer = parsed.rest;

            for (const f of parsed.frames) {
              const update = feed.apply(f);

              if (update?.kind === "changed") o.onChange(update.key);
              else if (update?.kind === "reload") o.onReload?.();
            }
          });
          res.on("end", closeUp);
          res.on("error", closeUp);
          res.on("close", closeUp);
        },
      );

      req.on("error", closeUp);
      current = req;
      req.end();
    } catch {
      closeUp();
    }
  }

  connect();

  return {
    live: () => live,
    stop: () => {
      stopped = true;
      clearTimeout(retry);
      current?.destroy();
      setLive(false);
    },
  };
}
