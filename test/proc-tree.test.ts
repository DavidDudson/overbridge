import { describe, expect, test } from "bun:test";
import { MuxKind } from "../src/mux";
import { muxHostOf, orphanProcs, strayHosts, workspaceOwners } from "../src/proc-tree";
import { agent, pane, procInfo, ROOT, tmuxServer, zellijServer } from "./helpers/proc-info";

describe("muxHostOf", () => {
  test("reads the session from a zellij server's socket path", () => {
    expect(muxHostOf(zellijServer(10, "workspaces"))).toMatchObject({ pid: 10, kind: MuxKind.Zellij, session: "workspaces" });
  });

  test("reads the session from the tmux daemon's attach", () => {
    expect(muxHostOf(tmuxServer(20, "workspaces"))).toMatchObject({ pid: 20, kind: MuxKind.Tmux, session: "workspaces" });
  });

  test("a tmux client (not a child of init) and a zellij client are not servers", () => {
    expect(muxHostOf(procInfo({ pid: 30, ppid: 5, comm: "tmux", command: "tmux attach -t =w" }))).toBeUndefined();
    expect(muxHostOf(procInfo({ pid: 31, comm: "zellij", command: "zellij attach w" }))).toBeUndefined();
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

describe("strayHosts", () => {
  const session = "workspaces";
  const zellijPanes = (host: number) => [pane(host + 1, host, "sidebar", "a")];

  test("a zellij server left running after the session moved to tmux is a stray", () => {
    const procs = [zellijServer(10, session), ...zellijPanes(10), tmuxServer(20, session), pane(21, 20, "sidebar", "a")];
    expect(strayHosts({ procs, root: ROOT, session, liveKind: MuxKind.Tmux, liveReachable: true }).map((h) => h.pid)).toEqual([10]);
  });

  describe("two zellij servers for one session", () => {
    const procs = [zellijServer(10, session, 9000, "/old/zellij"), ...zellijPanes(10), zellijServer(30, session, 60, "/new/zellij"), ...zellijPanes(30)];

    const stray = (isLiveExe: ((exe: string) => boolean) | undefined, liveReachable: boolean | undefined = true) =>
      strayHosts({ procs, root: ROOT, session, liveKind: MuxKind.Zellij, liveReachable, isLiveExe }).map((h) => h.pid);

    test("the one another zellij build started is a stray, whichever is older", () => {
      expect(stray((exe) => exe === "/new/zellij")).toEqual([10]);
      expect(stray((exe) => exe === "/old/zellij")).toEqual([30]);
    });

    test("none is a stray when the live one cannot be told apart, or the reachability check failed", () => {
      expect(stray(undefined)).toEqual([]);
      expect(stray(() => true)).toEqual([]);
      expect(strayHosts({ procs, root: ROOT, session, liveKind: MuxKind.Zellij, liveReachable: undefined, isLiveExe: (exe) => exe === "/new/zellij" })).toEqual([]);
    });
  });

  test("a zellij server its CLI cannot reach is a stray before up starts a new one", () => {
    const procs = [zellijServer(10, session), ...zellijPanes(10)];
    expect(strayHosts({ procs, root: ROOT, session, liveKind: MuxKind.Zellij, liveReachable: false }).map((h) => h.pid)).toEqual([10]);
  });

  test("a server of another session or another root is left alone", () => {
    const other = [zellijServer(10, "other"), ...zellijPanes(10), zellijServer(40, session), procInfo({ pid: 41, ppid: 40, env: { OVERBRIDGE_ROOT: "/elsewhere" } })];
    expect(strayHosts({ procs: other, root: ROOT, session, liveKind: MuxKind.Tmux, liveReachable: true })).toEqual([]);
  });
});

describe("orphanProcs", () => {
  const nx = (pid: number, ws: string, root = ROOT) => procInfo({ pid, comm: "node", env: { OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: ws } });
  const base = { root: ROOT, known: new Set(["live"]), folderExists: (ws: string) => ws === "folder-only", keep: new Set<number>() };

  test("names the processes of workspaces with no state entry and no folder", () => {
    const procs = [nx(1, "live"), nx(2, "gone"), nx(3, "gone"), nx(4, "folder-only"), nx(5, "@explore")];
    expect(orphanProcs({ ...base, procs })).toEqual([{ ws: "gone", pids: [2, 3] }]);
  });

  test("leaves another root's processes and the kept ones alone", () => {
    const procs = [nx(2, "gone", "/elsewhere"), nx(3, "gone")];
    expect(orphanProcs({ ...base, procs, keep: new Set([3]) })).toEqual([]);
  });
});
