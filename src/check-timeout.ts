
/** Where a run's time limit came from, shown in the "time limit" line `overbridge check` prints. */
/** `check-queue.timeout-rules` entry: a command that contains `match` gets `seconds`. */
export interface TimeoutRule {
  match: string;
  seconds: number;
}

