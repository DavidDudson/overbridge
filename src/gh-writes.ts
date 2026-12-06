// No imports: the agent hook runs on every tool call and loads this.

/**
 * What a Bash command wrote to GitHub that `overbridge gh`'s cache may hold: the PR or issue numbers it names, or (with none)
 * the live state of the workspace's open PRs, which a push, a new PR or an API write changes. Undefined for a read.
 */
export interface GhWrite {
  numbers: number[];
}

const ITEM_WRITE = /(?:^|[\s;&|(`])gh\s+(?:issue|pr)\s+(edit|comment|close|reopen|merge|ready|review|lock|unlock|transfer|delete|create)\b([^;&|\n]*)/g;
const API_WRITE = /(?:^|[\s;&|(`])gh\s+api\b[^;&|\n]*?(?:-X|--method)[ =]+(?:POST|PATCH|PUT|DELETE)\b/i;
const PUSH = /(?:^|[\s;&|(`])(?:git(?:\s+-[cC]\s+\S+)*\s+push|gh\s+stack\s+(?:push|submit|sync|rebase)|overbridge\s+(?:pr|ship))\b/;

export function ghWrites(cmd: string): GhWrite | undefined {
  const numbers = new Set<number>();
  let write = false;

  for (const m of cmd.matchAll(ITEM_WRITE)) {
    write = true;
    const n = /(?:^|\s)#?(\d+)(?=\s|$)/.exec(m[2] ?? "")?.[1] ?? /\/(?:issues|pull)\/(\d+)/.exec(m[2] ?? "")?.[1];

    // a `create` has no number yet: the repo's open PR state is what it moves
    if (n && m[1] !== "create") numbers.add(Number(n));
  }

  if (API_WRITE.test(cmd) || PUSH.test(cmd)) write = true;

  return write ? { numbers: [...numbers] } : undefined;
}
