import { Action, keyOf } from "./keys";

/** The sidebar's own keys, in one place so the help panel (`help-keys.ts`) lists the keys the pane really binds. */

/** The key that jumps to the performance tab, and the tab it reaches. */
export const PERF_KEY = "p";
export const PERF_TAB = "@perf";

/** Opens the artifacts viewer over this tab (`overbridge artifacts viewer`). */
export const ARTIFACTS_KEY = "A";

/** Flips the Workspaces cards between compact (one row each) and wide, for every sidebar. */
export const LAYOUT_KEY = keyOf(Action.View);

/** Ices this sidebar's workspace (`overbridge icebox`); the Tickets tab's frozen view thaws it. */
export const FREEZE_KEY = keyOf(Action.Freeze);

/** Pressed twice within `CLEANUP_ARM_MS`, removes this sidebar's workspace and discards its unsaved work. */
export const KILL_KEY = keyOf(Action.Delete);

/** Cycles how the workspaces are ordered: a-z, by status, by age, then by each decorator that gives a sort. */
export const SORT_KEY = keyOf(Action.Sort);

/**
 * Switches the Workspaces frame between the lanes and each decorator's groups (`src/decorators.ts`); only while a
 * decorator gives groups. `b`, as the Stats tab's group-by key.
 */
export const GROUP_KEY = "b";

/** Toggles the focused list: only the workspaces that want you, have stopped, or are review environments. */
export const FOCUS_KEY = "f";

/** Opens the new-workspace prompt. */
export const NEW_KEY = keyOf(Action.New);

/** Jumps to the next tab that needs attention (`overbridge next`); also Alt+w on tmux. */
export const NEXT_KEY = "a";

/** Shows or hides the hotkey help panel; a click on the bottom border's hint does the same. */
export const HELP_KEY = "?";

export const REVIEW_KEY = "R";

/** Space shows this pane's own card in full. */
export const EXPAND_KEY = keyOf(Action.Expand);

/** How long a held digit waits for a second one before it goes to its one-digit tab. */
export const DIGIT_MS = 600;
