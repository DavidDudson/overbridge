import { describe, expect, test } from "bun:test";
import { AgentKind } from "../src/agent-kind";
import { type AgentRule, matchingRule, ruleMatches } from "../src/agent-rules";
import type { ItemFacts } from "../src/pm/provider";

const rule = (over: Partial<AgentRule> = {}): AgentRule => ({ agent: AgentKind.Agy, priority: [], labels: [], parent: [], ...over });
const facts = (over: Partial<ItemFacts> = {}): ItemFacts => ({ priority: "Medium", labels: [], ancestors: [], ...over });

describe("ruleMatches", () => {
  test("every criterion a rule sets must match, any value within one, ignoring case", () => {
    const debt = rule({ priority: ["Low", "Lowest"], labels: ["tech-debt"] });

    expect(ruleMatches(debt, facts({ priority: "lowest", labels: ["infra", "Tech-Debt"] }))).toBe(true);
    expect(ruleMatches(debt, facts({ priority: "High", labels: ["tech-debt"] }))).toBe(false);
    expect(ruleMatches(debt, facts({ priority: "Low", labels: ["infra"] }))).toBe(false);
  });

  test("a priority rule never matches an item with no priority", () => {
    expect(ruleMatches(rule({ priority: ["Low"] }), facts({ priority: "" }))).toBe(false);
  });

  test("a parent matches any item above, by its full id", () => {
    expect(ruleMatches(rule({ parent: ["eng-100"] }), facts({ ancestors: ["ENG-200", "ENG-100"] }))).toBe(true);
    expect(ruleMatches(rule({ parent: ["Acme/App#42"] }), facts({ ancestors: ["acme/app#42"] }))).toBe(true);
    expect(ruleMatches(rule({ parent: ["acme/app#42"] }), facts({ ancestors: ["acme/other#42"] }))).toBe(false);
  });

  test("a label is compared whole, so a leading # is part of it", () => {
    expect(ruleMatches(rule({ labels: ["urgent"] }), facts({ labels: ["#urgent"] }))).toBe(false);
  });
});

describe("matchingRule", () => {
  test("the first matching rule wins, and -1 means none", () => {
    const rules = [rule({ labels: ["spike"], agent: AgentKind.Claude }), rule({ labels: ["tech-debt"] }), rule({ labels: ["tech-debt"], agent: AgentKind.Claude })];

    expect(matchingRule(rules, facts({ labels: ["tech-debt"] }))).toBe(1);
    expect(matchingRule(rules, facts({ labels: ["feature"] }))).toBe(-1);
  });
});
