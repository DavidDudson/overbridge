/** How often the merged-PR sweep runs: obd's timer takes each interval's claim (`mergeSweepAt`), and `top sweep` skips a workspace checked within it. */
export const MERGE_SWEEP_MS = 60_000;
