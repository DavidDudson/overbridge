import type { ItemFacts, ItemNode, NewItem, Provider, WorkItem } from "../../src/pm/provider";
import { ItemStatus, slug } from "../../src/pm/provider";

export type FakeCreated = NewItem & { id: string };

/** An item's priority and labels for `facts`; its ancestors come from `parents`. */
export type FakeFacts = Readonly<Record<string, { priority?: string; labels?: string[] }>>;

/**
 * In-memory provider for tests. `calls` counts `title` fetches and `factCalls` `facts` fetches; `created` records
 * `createItem` calls; `parents` maps an item id to its parent's.
 */
export function fakeProvider(
  items: WorkItem[] = [],
  name: "github" | "jira" = "github",
  done: readonly string[] = [],
  parents: Readonly<Record<string, string>> = {},
  facts: FakeFacts = {},
): Provider & { calls: number; factCalls: number; created: FakeCreated[]; bodies: Map<string, string>; comments: Map<string, string[]> } {
  const byId = new Map(items.map((i) => [i.id, i]));
  const bodies = new Map<string, string>();
  const comments = new Map<string, string[]>();
  const doneIds: string[] = [...done];
  const created: FakeCreated[] = [];
  let next = 1000;

  return {
    name,
    calls: 0,
    factCalls: 0,
    created,
    bodies,
    comments,
    idFromBranch: (branch) => /(?:^|\/)([A-Z]+-\d+|\d+)(?:-|$)/.exec(branch)?.[1],
    link: (id) => `https://fake.test/items/${id}`,
    title(id) {
      this.calls++;

      return byId.get(id)?.title;
    },
    status: (id) => (doneIds.includes(id) ? ItemStatus.Done : byId.has(id) ? ItemStatus.Open : undefined),
    lineage(id) {
      const climb = (key: string, seen: readonly string[]): ItemNode[] => {
        const item = byId.get(key);

        if (!item || seen.includes(key)) {
          return [];
        }

        const parent = parents[key];
        const node: ItemNode = { id: key, title: item.title, status: doneIds.includes(key) ? "Done" : "Open", url: `https://fake.test/items/${key}` };

        return [...(parent ? climb(parent, [...seen, key]) : []), node];
      };

      return climb(id, []);
    },
    facts(id): ItemFacts | undefined {
      this.factCalls++;

      if (!byId.has(id)) {
        return undefined;
      }

      const ancestors = this.lineage(id).map((n) => n.id).slice(0, -1).toReversed();

      return { priority: facts[id]?.priority ?? "", labels: facts[id]?.labels ?? [], ancestors };
    },
    assigned: () => items,
    itemTypes: () => [],
    branchName: (item) => `feat/${item.id}-${slug(item.title)}${item.stamp ? `-${item.stamp}` : ""}`,
    workspaceName: (id, repo) => (name === "jira" ? id : `gh-${repo}-${id}`),
    createItem(item) {
      const id = String(next++);
      const work = { id, title: item.title, url: `https://fake.test/items/${id}` };
      byId.set(id, work);
      bodies.set(id, item.body);
      created.push({ ...item, id });

      return work;
    },
    updateItemBody(id, body) {
      if (!byId.has(id)) throw new Error(`no such item ${id}`);
      bodies.set(id, body);
    },
    parentOf: (id) => parents[id],
    closeItem(id) {
      if (!byId.has(id)) throw new Error(`no such item ${id}`);
      doneIds.push(id);
    },
    commentItem(id, text) {
      const list = comments.get(id) ?? [];

      if (list.includes(text)) return false;
      comments.set(id, [...list, text]);

      return true;
    },
    findByBody(phrase) {
      for (const [id, body] of bodies) if (body.includes(phrase)) return byId.get(id);

      return undefined;
    },
  };
}
