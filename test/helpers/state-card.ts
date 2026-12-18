import type { StateCard, StateLine } from "../../src/state-card";
import type { Entry } from "../../src/sidebar";

const line = (key: string, kind: string, text: string, color: string, glyph = "Hand"): StateLine => ({ key, class: kind, glyph, color, text });

/** The card the state machine gives a workspace whose agent is in `state`, as the registry words it: for tests that build a card from the agent facts they mean. */
export function cardOf(e: Pick<Entry, "state" | "checks" | "section" | "proposals">): StateCard {
  const watching = e.section === "watching" ? [line("rest.watching", "rest", "watching", "cyan", "Watching")] : [];
  const pending = e.proposals ? [{ kind: "comment-approval", count: e.proposals, since: 0 }] : [];
  const base = { chips: [] as StateLine[], pending };

  if (e.proposals) return { ...base, headline: line("pending.comments", "pending", `${e.proposals} comment${e.proposals === 1 ? "" : "s"} to approve`, "yellow", "Comments") };

  if (e.state === "waiting") return { ...base, headline: line("pending.permission", "pending", "permission needed", "yellow") };

  if (e.checks?.running) return { ...base, headline: line("run.check", "running", "checking", "blue", "PlayCircle"), chips: watching };

  if (e.checks?.waiting) return { ...base, headline: line("wait.check", "waiting", "check queued", "grey", "Hourglass"), chips: watching };

  if (e.state === "busy") return { ...base, headline: line("run.working", "running", "working", "blue", "Cog"), chips: watching };

  if (e.state === "bg") return { ...base, headline: line("run.background", "running", "background tasks", "cyan", "HourglassDone"), chips: watching };

  if (e.checks?.waiting) return { ...base, headline: line("wait.check", "waiting", "check queued", "grey", "Hourglass"), chips: watching };

  if (watching[0]) return { ...base, headline: watching[0] };

  if (e.state === "end") return { ...base, headline: line("rest.ended", "rest", "session ended", "grey", "Off") };

  if (!e.state || e.state === "empty") return { ...base, headline: line("rest.nosession", "rest", "no session", "grey", "Unknown") };

  return { ...base, headline: line("rest.idle", "rest", "agent idle", "grey", "Idle") };
}

/** `e` with the card its own agent facts give. */
export const withCard = (e: Entry): Entry => (e.section === "orchestration" ? e : { ...e, card: cardOf(e) });
