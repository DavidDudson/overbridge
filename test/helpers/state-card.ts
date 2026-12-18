import type { Entry } from "../../src/sidebar";
import type { StateCard, StateLine } from "../../src/state-card";

const line = (key: string, kind: string, text: string, color: string, glyph = "Hand"): StateLine => ({ key, class: kind, glyph, color, text });

type Facts = Pick<Entry, "state" | "checks" | "section" | "proposals">;

/** The headline the state machine words for a workspace whose agent and checks are as `e` says: the first rule that holds, in the registry's priority. */
const HEADLINES: readonly [applies: (e: Facts) => boolean, headline: () => StateLine][] = [
  [(e) => Boolean(e.proposals), () => line("pending.comments", "pending", "comments to approve", "yellow", "Comments")],
  [(e) => e.state === "waiting", () => line("pending.permission", "pending", "permission needed", "yellow")],
  [(e) => Boolean(e.checks?.running), () => line("run.check", "running", "checking", "blue", "PlayCircle")],
  [(e) => Boolean(e.checks?.waiting), () => line("wait.check", "waiting", "check queued", "grey", "Hourglass")],
  [(e) => e.state === "busy", () => line("run.working", "running", "working", "blue", "Cog")],
  [(e) => e.state === "bg", () => line("run.background", "running", "background tasks", "cyan", "HourglassDone")],
  [(e) => e.section === "watching", () => line("rest.watching", "rest", "watching", "cyan", "Watching")],
  [(e) => e.state === "end", () => line("rest.ended", "rest", "session ended", "grey", "Off")],
  [(e) => !e.state || e.state === "empty", () => line("rest.nosession", "rest", "no session", "grey", "Unknown")],
];

const WATCHING = (): StateLine => line("rest.watching", "rest", "watching", "cyan", "Watching");

/** The card the state machine gives a workspace whose agent is in `state`, as the registry words it: for tests that build a card from the agent facts they mean. */
export function cardOf(e: Facts): StateCard {
  const rule = HEADLINES.find(([applies]) => applies(e));
  const headline = rule ? rule[1]() : line("rest.idle", "rest", "agent idle", "grey", "Idle");
  const watched = e.section === "watching" && headline.key !== "rest.watching" && headline.class !== "pending";

  return { headline, chips: watched ? [WATCHING()] : [], pending: [] };
}

/** `e` with the card its own agent facts give. */
export const withCard = (e: Entry): Entry => (e.section === "orchestration" ? e : { ...e, card: cardOf(e) });
