import { deliverTo, sendWatchTask } from "./watch-run";
import { defaultMux } from "./mux";
import { requireTab, TabFocus } from "./tab";
import { beginRemoval, Landing } from "./remove";
import { CleanupCause } from "./cleanup-log";
import { typeInto } from "./send";
import { icebox, thaw } from "./icebox";
import { IceboxReason, type WatchEntry } from "./state";

/** What the Rust tick sends an effect on stdin: only the fields that effect reads are present. */
export interface WatchEffectInput {
  ws?: string;
  prompt?: string;
  entry?: WatchEntry;
  next?: string;
}

/** What an effect answers: each effect's own result, or `null` where it found nothing. */
export type WatchEffectValue =
  | Awaited<ReturnType<typeof sendWatchTask>>
  | NonNullable<ReturnType<typeof beginRemoval>>
  | boolean
  | null;

/** One effect or on-demand read for the Rust tick: `input` is parsed from stdin, the answer is printed as JSON. A throw is the caller's `{error}`. */
export async function watchEffect(kind: string, input: WatchEffectInput): Promise<WatchEffectValue> {
  switch (kind) {
    case "deliver":
      // SAFETY: the Rust tick sends the WatchEntry it read from state.json
      return sendWatchTask(input.entry as WatchEntry, String(input.prompt));
    case "nudge":
      typeInto(String(input.ws), String(input.prompt));

      return true;
    case "remove":
      return beginRemoval(String(input.ws), { landing: Landing.IfFocused, cause: CleanupCause.Watching }) ?? null;
    case "thaw":
      thaw(String(input.ws));

      return true;
    case "wake-deliver":
      return deliverTo(String(input.ws), String(input.prompt), defaultMux());
    case "wake-thaw": {
      const mux = defaultMux();

      thaw(String(input.ws), { prompt: String(input.prompt) }, { open: (name, first) => requireTab(name, first, TabFocus.Background, mux, true) });

      return true;
    }

    case "wake-icebox":
      await icebox(String(input.ws), { reason: IceboxReason.CheckWait, next: String(input.next) });

      return true;
    default:
      throw new Error(`unknown watch effect ${kind}`);
  }
}
