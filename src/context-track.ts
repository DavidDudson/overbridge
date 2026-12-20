/**
 * The shape of one turn's context record: where a turn's context growth came from, read from Claude's transcript. Rust
 * (`crates/ob-turn/src/context.rs`) writes it; the stats views here read it.
 */

/** What a load is: startup memory files, a memory or rule pulled in by reading a folder, and the other harness additions. */
type LoadKind = "memory" | "nested" | "skills" | "mcp" | "agents" | "hook" | "session";

/** One tool call's place in the context. */
export interface ContextCall {
  id: string;
  tool?: string;
  /** Context size of the call that asked for it. */
  before: number;
  /** Context size of the next call, which has the result in it. Absent when no call followed. */
  after?: number;
  /** Tokens its result added, an estimate once loads and parallel calls are taken out. Absent with no `after`. */
  added?: number;
}

/** Context a harness addition put in, with the source it came from. */
interface ContextLoad {
  kind: LoadKind;
  /** The file (shortened to `~/…`) or the name of the addition. */
  src: string;
  /** Estimated tokens. */
  tokens: number;
  /** The call whose result it arrived beside, absent for one that came with the prompt or the session. */
  call?: string;
}

/** What one turn's transcript lines did to the context. */
export interface TurnContext {
  /** Context size before the turn (the previous turn's end); absent when it is not known. */
  start?: number;
  /** Context size after the turn's last call and its reply. */
  end: number;
  /** `end - start`: negative when a compaction shrank it. */
  added?: number;
  calls: ContextCall[];
  loads: ContextLoad[];
}
