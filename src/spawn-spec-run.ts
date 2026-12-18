/** The real reader behind `GET /ws/<ws>/spawn/agent`. Loaded on the first request only: the launch code pulls in the whole CLI. */
import type { SpawnSpec } from "./spawn-spec";

export const realAgentSpawn = async (ws: string): Promise<SpawnSpec> => (await import("./commands")).agentSpawnSpec(ws);
