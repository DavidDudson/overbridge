/**
 * Redraw pacing for the panes: `coalesce` caps how often a draw runs (a burst of server events or file changes
 * becomes one draw per budget, the last request always honoured), `debounce` waits for a burst to end (a resize
 * storm becomes one draw). Both take an injectable clock, so tests drive them with a fake one.
 */

/** A timer's id, as `Clock.setTimer` hands it out. */
export type TimerId = number;

export interface Clock {
  now(): number;
  setTimer(fn: () => void, ms: number): TimerId;
  clearTimer(id: TimerId): void;
}

const live = new Map<TimerId, ReturnType<typeof setTimeout>>();
let nextId = 0;

export const realClock: Clock = {
  now: () => Date.now(),
  setTimer(fn, ms) {
    const id = ++nextId;

    live.set(id, setTimeout(() => {
      live.delete(id);
      fn();
    }, ms));

    return id;
  },
  clearTimer(id) {
    clearTimeout(live.get(id));
    live.delete(id);
  },
};

/** Most redraws a second for work an event triggers. */
export const MAX_FPS = 10;

/** Frame budget in ms for `MAX_FPS`. */
export const FRAME_MS = Math.floor(1_000 / MAX_FPS);

/** How long a resize burst must be quiet before the pane redraws. */
export const RESIZE_QUIET_MS = 40;

export interface Paced {
  /** Ask for a run: now when the budget allows, else once the budget has passed. Any number of requests in a wait make one run. */
  request(): void;
  /** Drop a waiting run. */
  cancel(): void;
}

/** `fn` at most once per `minIntervalMs`: the first request runs at once, later ones in a burst run once at the end of the budget. */
export function coalesce(fn: () => void, minIntervalMs: number = FRAME_MS, clock: Clock = realClock): Paced {
  let lastRunAt = -Infinity;
  let timerId: TimerId = 0;
  let isWaiting = false;

  const run = () => {
    isWaiting = false;
    lastRunAt = clock.now();
    fn();
  };

  return {
    request() {
      if (isWaiting) return;
      const wait = lastRunAt + minIntervalMs - clock.now();

      if (wait <= 0) return run();
      isWaiting = true;
      timerId = clock.setTimer(run, wait);
    },
    cancel() {
      if (isWaiting) clock.clearTimer(timerId);
      isWaiting = false;
    },
  };
}

/** `fn` once `quietMs` after the last request. */
export function debounce(fn: () => void, quietMs: number = RESIZE_QUIET_MS, clock: Clock = realClock): Paced {
  let timerId: TimerId = 0;
  let isWaiting = false;

  return {
    request() {
      if (isWaiting) clock.clearTimer(timerId);
      isWaiting = true;
      timerId = clock.setTimer(() => {
        isWaiting = false;
        fn();
      }, quietMs);
    },
    cancel() {
      if (isWaiting) clock.clearTimer(timerId);
      isWaiting = false;
    },
  };
}

/**
 * Wire a pane's resize handling: `onEvent` (when given) runs at once on every event, for work that is cheap (invalidate the
 * painter), and `redraw` once the burst is quiet. Returns the stop function.
 */
export function onResize(out: { on(event: "resize", fn: () => void): void; off(event: "resize", fn: () => void): void }, redraw: () => void, onEvent?: () => void, clock: Clock = realClock): () => void {
  const quiet = debounce(redraw, RESIZE_QUIET_MS, clock);

  const handler = () => {
    onEvent?.();
    quiet.request();
  };

  out.on("resize", handler);

  return () => {
    quiet.cancel();
    out.off("resize", handler);
  };
}
