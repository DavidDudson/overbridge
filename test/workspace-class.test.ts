import { describe, expect, test } from "bun:test";
import type { Provider } from "../src/pm/provider";
import { type PriorityClass, defaultCheckQueue, type ProjectConfig } from "../src/project-config";
import { type ClaimContext, workspaceClass } from "../src/workspace-class";

const CLASSES: readonly PriorityClass[] = [
  { name: "high", icon: "󰜷" },
  { name: "normal", icon: "󰜋", default: true },
  { name: "low", icon: "󰜮" },
];

/** A provider whose item id is the branch's second segment, such as `feat/TIP-3-x` giving `TIP-3`. */
// SAFETY: workspaceClass reaches the provider only through itemIdOf, which calls idFromBranch and nothing else
const make = (): Provider => ({ idFromBranch: (branch: string) => branch.split("/")[1]?.split("-").slice(0, 2).join("-") }) as Provider;

// SAFETY: workspaceClass reads only projectManagement and checkQueue from the config
const configWith = (queue: Partial<ProjectConfig["checkQueue"]>): ProjectConfig =>
  ({
    projectManagement: { name: "jira", project: "TIP" },
    checkQueue: { ...defaultCheckQueue(), classes: CLASSES, ...queue },
  }) as ProjectConfig;

const noFacts = () => undefined;

const claim = (queue: Partial<ProjectConfig["checkQueue"]>, branch: string): ClaimContext => ({ config: configWith(queue), dir: "/nowhere", branch });

describe("workspaceClass", () => {
  test("takes the highest class across claims, with item rules resolved from the branch", () => {
    const lowRepo = claim({ priority: "low" }, "chore/ENG-1-x");
    const tipRepo = claim({ priorityRules: [{ priority: "high", item: "^TIP-" }] }, "feat/TIP-3-x");
    expect(workspaceClass([lowRepo, tipRepo], noFacts, make)).toEqual({ name: "high", rank: 0, icon: "󰜷" });
  });

  test("a claim no rule or repo priority names gets the default class", () => {
    expect(workspaceClass([claim({}, "feat/ENG-2-y")], noFacts, make)?.name).toBe("normal");
  });

  test("the first matching rule wins and an unknown priority name falls to the default class", () => {
    const first = claim({ priorityRules: [{ priority: "low", branch: "^feat/" }, { priority: "high", branch: "^feat/" }] }, "feat/ENG-2-y");
    expect(workspaceClass([first], noFacts, make)?.name).toBe("low");
    expect(workspaceClass([claim({ priority: "typo" }, "feat/ENG-2-y")], noFacts, make)).toEqual({ name: "normal", rank: 1, icon: "󰜋" });
  });

  test("a type rule never matches a claim whose item facts are unknown", () => {
    const typed = { ...claim({ priorityRules: [{ priority: "high", type: "^Story$" }] }, "feat/ENG-2-y"), repo: "web" };
    expect(workspaceClass([typed], noFacts, make)?.name).toBe("normal");
  });

  test("no claims, no class", () => {
    expect(workspaceClass([], noFacts, make)).toBeUndefined();
  });

  test("a type or label rule reads the claim's item facts by repo and item id", () => {
    const rules = { priorityRules: [{ priority: "low", label: "^tech-debt$" }, { priority: "high", type: "^Story$" }] };
    const story = { ...claim(rules, "feat/ENG-2-y"), repo: "web" };
    const asked: string[] = [];

    const factsOf = (repo: string, item: string) => {
      asked.push(`${repo} ${item}`);

      return item === "ENG-2" ? { type: "Story", labels: [] } : undefined;
    };

    expect(workspaceClass([story], factsOf, make)?.name).toBe("high");
    expect(workspaceClass([{ ...claim(rules, "feat/ENG-3-z"), repo: "web" }], factsOf, make)?.name).toBe("normal");
    expect(asked).toEqual(["web ENG-2", "web ENG-3"]);
  });

  test("rules without type or label never read item facts", () => {
    const factsOf = () => {
      throw new Error("read item facts");
    };

    expect(workspaceClass([{ ...claim({ priorityRules: [{ priority: "high", item: "^ENG-" }] }, "feat/ENG-2-y"), repo: "web" }], factsOf, make)?.name).toBe("high");
  });
});
