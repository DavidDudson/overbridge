
/** The coding agent a workspace runs: Claude Code, or Google's Antigravity CLI (`agy`). The hook imports this, so it imports nothing. */
export const AgentKind = { Claude: "claude", Agy: "agy" } as const;

export type AgentKind = (typeof AgentKind)[keyof typeof AgentKind];
