import { describe, expect, test } from "bun:test";
import { muxHostOf, orphanProcs, liveHostOf, workspaceOwners, workspacePids } from "../src/proc-tree";
import { agent, pane, procInfo, ROOT, tmuxServer } from "./helpers/proc-info";

describe("muxHostOf", () => {
  test("reads the session from the tmux daemon's attach", () => {
    expect(muxHostOf(tmuxServer(20, "workspaces"))).toMatchObject({ pid: 20, session: "workspaces" });
  });

  test("a tmux client (not a child of init) is not a server", () => {
    expect(muxHostOf(procInfo({ pid: 30, ppid: 5, comm: "tmux", command: "tmux attach -t =w" }))).toBeUndefined();
  });
});

describe("workspaceOwners", () => {
  test("a pane belongs to the workspace its --ws names, and an agent's children to its OVERBRIDGE_NAME", () => {
    const procs = [
      tmuxServer(1000, "w"),
      pane(1001, 1000, "sidebar", "a"),
      ...agent(1002, 1000, "b"),
      procInfo({ pid: 1004, ppid: 1003, comm: "node", command: "node nx daemon", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "b" } }),
    ];

    const owners = workspaceOwners(procs);
    expect(owners.get(1001)).toBe("a");
    expect([owners.get(1002), owners.get(1003), owners.get(1004)]).toEqual(["b", "b", "b"]);
    expect(owners.has(1000)).toBe(false);
  });

  test("a daemon reparented to init keeps its workspace from the variable it inherited", () => {
    const owners = workspaceOwners([procInfo({ pid: 7, ppid: 1, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "gone" } })]);
    expect(owners.get(7)).toBe("gone");
  });

  test("a script that only mentions an overbridge command names no workspace", () => {
    const procs = [
      procInfo({ pid: 7, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "live" } }),
      procInfo({ pid: 8, ppid: 7, comm: "sh", command: "sh -c sleep 9 # overbridge claude deleted", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "live" } }),
    ];

    expect(workspaceOwners(procs).get(8)).toBe("live");
  });

  test("an empty OVERBRIDGE_NAME names no workspace", () => {
    const owners = workspaceOwners([procInfo({ pid: 7, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "" } }), procInfo({ pid: 8, ppid: 7 })]);
    expect(owners.size).toBe(0);
  });
});

describe("liveHostOf", () => {
  const session = "workspaces";

  test("finds the tmux server of the session that runs this root's panes", () => {
    const procs = [tmuxServer(20, session), pane(21, 20, "sidebar", "a")];
    expect(liveHostOf({ procs, root: ROOT, session })?.pid).toBe(20);
  });

  test("a server of another session or another root is not the live one", () => {
    const other = [tmuxServer(10, "other"), pane(11, 10, "sidebar", "a"), tmuxServer(40, session), procInfo({ pid: 41, ppid: 40, env: { OVERBRIDGE_ROOT: "/elsewhere" } })];
    expect(liveHostOf({ procs: other, root: ROOT, session })).toBeUndefined();
  });
});

describe("orphanProcs", () => {
  const nx = (pid: number, ws: string, root = ROOT) => procInfo({ pid, comm: "node", env: { OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: ws } });
  const base = { root: ROOT, known: new Set(["live"]), holdsWorkspace: (ws: string) => ws === "folder-only", keep: new Set<number>() };

  test("names the processes of workspaces with no state entry and no folder holding a workspace", () => {
    const procs = [nx(1, "live"), nx(2, "gone"), nx(3, "gone"), nx(4, "folder-only"), nx(5, "@explore")];
    expect(orphanProcs({ ...base, procs })).toEqual([{ ws: "gone", pids: [2, 3] }]);
  });

  test("leaves another root's processes and the kept ones alone", () => {
    const procs = [nx(2, "gone", "/elsewhere"), nx(3, "gone")];
    expect(orphanProcs({ ...base, procs, keep: new Set([3]) })).toEqual([]);
  });
});

describe("workspacePids", () => {
  const nx = (pid: number, ws: string, root = ROOT) => procInfo({ pid, comm: "node", env: { OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: ws } });

  test("lists the workspace's processes and their children, apart from the kept ones and another root's", () => {
    const procs = [nx(10, "ws"), procInfo({ pid: 11, ppid: 10, comm: "esbuild" }), nx(12, "other"), nx(13, "ws", "/elsewhere"), nx(14, "ws")];
    expect(workspacePids({ procs, root: ROOT, ws: "ws", keep: new Set([14]) })).toEqual([10, 11]);
  });

  test("a child whose environment ps cannot read takes its root from its parent", () => {
    const procs = [nx(10, "ws"), procInfo({ pid: 11, ppid: 10, comm: "sleep", env: {} }), nx(12, "ws", "/elsewhere"), procInfo({ pid: 13, ppid: 12, env: {} })];
    expect(workspacePids({ procs, root: ROOT, ws: "ws", keep: new Set() })).toEqual([10, 11]);
    expect(orphanProcs({ procs, root: ROOT, known: new Set(), holdsWorkspace: () => false, keep: new Set() })).toEqual([{ ws: "ws", pids: [10, 11] }]);
  });
});
