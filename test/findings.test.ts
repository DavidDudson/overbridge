import { describe, expect, test } from "bun:test";
import { appendFileSync, mkdtempSync, readFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { clusters, dispositionFrom, type Disposition, findingFrom, findingsStats, noiseRate, REASON_IDS, renderFindingsStats, type Resolved, resolve, sameIssue, severityOfBot, sourceOfLogin, type StoredFinding, summaryOf, threadFindings } from "../src/findings";
import { jsonItems } from "../src/findings-cmd";
import { fileFindingsStore } from "../src/findings-store";
import { panelRecords } from "../src/findings-panel";
import { aggregate } from "../src/review-aggregate";

const f = (o: Partial<StoredFinding> & { id: string }): StoredFinding => ({ kind: "finding", at: 1, ws: "w", source: "panel", reviewer: "security", file: "src/a.ts", line: 10, severity: "nit", category: "c", summary: "s", recommendation: "r", ...o });

const dis = (id: string, o: Partial<Disposition> = {}): Disposition => ({ kind: "disposition", at: 2, ws: "w", id, outcome: "actioned", note: "applied the fix", by: "agent", ...o });

describe("dispositionFrom", () => {
  const ok = { id: "a", outcome: "not-actioned", reason: "incorrect-claim", note: "the caller validates the input" };

  test("accepts a reason and a note", () => {
    const d = dispositionFrom(ok, "w", 5);
    expect(d.ok && d.value).toMatchObject({ kind: "disposition", id: "a", reason: "incorrect-claim", ws: "w", at: 5, by: "agent" });
  });

  test("not-actioned needs a reason from the taxonomy", () => {
    expect(dispositionFrom({ ...ok, reason: undefined }, "w", 1)).toMatchObject({ ok: false, error: expect.stringContaining("needs a reason") });
    expect(dispositionFrom({ ...ok, reason: "meh" }, "w", 1)).toMatchObject({ ok: false, error: expect.stringContaining('got "meh"') });
  });

  test("every outcome needs a one-line note", () => {
    expect(dispositionFrom({ ...ok, note: "" }, "w", 1).ok).toBe(false);
    expect(dispositionFrom({ ...ok, note: "short" }, "w", 1).ok).toBe(false);
    expect(dispositionFrom({ ...ok, note: "x".repeat(300) }, "w", 1).ok).toBe(false);
    expect(dispositionFrom({ id: "a", outcome: "actioned" }, "w", 1).ok).toBe(false);
  });

  test("ignored is the last resort and needs a real justification", () => {
    expect(dispositionFrom({ ...ok, reason: "ignored", note: "not useful" }, "w", 1)).toMatchObject({ ok: false, error: expect.stringContaining("last resort") });
    expect(dispositionFrom({ ...ok, reason: "ignored", note: "no category fits: a design remark about the product" }, "w", 1).ok).toBe(true);
  });

  test("an actioned finding takes no reason; fix and duplicateOf only go where they belong", () => {
    expect(dispositionFrom({ id: "a", outcome: "actioned", note: "applied the fix", reason: "duplicate" }, "w", 1).ok).toBe(false);
    expect(dispositionFrom({ id: "a", outcome: "actioned", note: "applied the fix", fix: "different" }, "w", 1).ok).toBe(true);
    expect(dispositionFrom({ ...ok, fix: "different" }, "w", 1).ok).toBe(false);
    expect(dispositionFrom({ ...ok, duplicateOf: "b" }, "w", 1).ok).toBe(false);
    expect(dispositionFrom({ ...ok, reason: "duplicate", duplicateOf: "b" }, "w", 1)).toMatchObject({ ok: true, value: { duplicateOf: "b" } });
  });

  test("the taxonomy has no repeated id and keeps ignored", () => {
    expect(new Set(REASON_IDS).size).toBe(REASON_IDS.length);
    expect(REASON_IDS).toContain("ignored");
  });
});

describe("findingFrom", () => {
  test("needs a source and the full text, and makes an id", () => {
    expect(findingFrom({ recommendation: "x" }, "w", 1).ok).toBe(false);
    expect(findingFrom({ source: "copilot" }, "w", 1).ok).toBe(false);
    const r = findingFrom({ source: "copilot", reviewer: "Copilot", file: "a.ts", line: 3, recommendation: "Use a Set here.\nIt is faster." }, "w", 1);
    expect(r.ok && r.value).toMatchObject({ source: "copilot", severity: "unrated", summary: "Use a Set here.", line: 3 });
    expect(r.ok && r.value.id).toMatch(/^b-/);
  });
});

describe("bots", () => {
  test("the source comes from the login", () => {
    expect(sourceOfLogin("coderabbitai[bot]")).toBe("coderabbit");
    expect(sourceOfLogin("copilot-pull-request-reviewer[bot]")).toBe("copilot");
    expect(sourceOfLogin("dependabot[bot]")).toBe("other-bot");
  });

  test("CodeRabbit's badge gives the severity and the summary skips it", () => {
    const body = "_⚠️ Potential issue_ | _🟠 Major_\n\n**Guard the null path.**\n\nDetails.";
    expect(severityOfBot("coderabbit", body)).toBe("change-requested");
    expect(severityOfBot("coderabbit", "_🧹 Nitpick_ | _🔵 Trivial_\n\n**Rename x**")).toBe("nit");
    expect(severityOfBot("copilot", body)).toBe("unrated");
    expect(summaryOf(body)).toBe("Guard the null path.");
    expect(summaryOf("<!-- hidden -->\nPlain first line\nsecond")).toBe("Plain first line");
  });

  test("a bot thread is one finding with its full first comment; a human thread is none", () => {
    const long = "Do this.\n" + "detail ".repeat(200);

    const out = threadFindings(
      [
        { id: "PRRT_1", path: "a.ts", line: 4, bot: true, comments: [{ author: "copilot-pull-request-reviewer[bot]", bot: true, body: long }, { author: "me", bot: false, body: "ok" }] },
        { id: "PRRT_2", path: "b.ts", bot: false, comments: [{ author: "alice", bot: false, body: "please change" }] },
      ],
      { ws: "w", repo: "r", pr: 7 },
      9,
    );

    expect(out).toHaveLength(1);
    expect(out[0]).toMatchObject({ source: "copilot", thread: "PRRT_1", file: "a.ts", line: 4, pr: 7, repo: "r", recommendation: long.trim() });
    // re-reading the same PR gives the same id
    expect(threadFindings([{ id: "PRRT_1", path: "a.ts", line: 4, bot: true, comments: [{ author: "copilot-pull-request-reviewer[bot]", bot: true, body: long }] }], { ws: "w" }, 99)[0]!.id).toBe(out[0]!.id);
  });
});

describe("resolve", () => {
  test("the newest finding per id wins and a disposition made after it applies, by id or thread", () => {
    const { findings } = resolve([f({ id: "a", at: 1, summary: "old" }), f({ id: "a", at: 5, summary: "new" }), f({ id: "b", thread: "T", at: 1 }), dis("a", { at: 6 }), dis("T", { at: 2, outcome: "not-actioned", reason: "duplicate" })]);
    expect(findings.find((x) => x.id === "a")).toMatchObject({ summary: "new", disposition: { outcome: "actioned" } });
    expect(findings.find((x) => x.id === "b")?.disposition?.reason).toBe("duplicate");
  });

  test("a decision older than a rerun's finding does not carry over; the newest decision wins", () => {
    const { findings } = resolve([dis("a", { at: 2 }), f({ id: "a", at: 5 }), f({ id: "c", at: 1 }), dis("c", { at: 2 }), dis("c", { at: 3, outcome: "not-actioned", reason: "low-value" })]);
    expect(findings.find((x) => x.id === "a")?.disposition).toBeUndefined();
    expect(findings.find((x) => x.id === "c")?.disposition?.reason).toBe("low-value");
  });

  test("a finding recorded again later keeps its first date, so an earlier decision still applies", () => {
    const { findings } = resolve([f({ id: "a", at: 1 }), dis("a", { at: 2, outcome: "not-actioned", reason: "low-value" }), f({ id: "a", at: 9, summary: "reread" })]);
    expect(findings).toHaveLength(1);
    expect(findings[0]).toMatchObject({ summary: "reread", at: 1, disposition: { reason: "low-value" } });
  });

  test("decisions are per workspace and the window drops old findings", () => {
    const { findings } = resolve([f({ id: "a", ws: "x", at: 10 }), f({ id: "a", ws: "y", at: 10 }), dis("a", { ws: "x", at: 11 }), f({ id: "old", at: 1 })], 5);
    expect(findings.map((x) => [x.ws, !!x.disposition])).toEqual([["x", true], ["y", false]]);
  });
});

describe("overlap", () => {
  const cr = f({ id: "1", source: "coderabbit", reviewer: "coderabbitai[bot]", line: 10, summary: "Missing null check on user lookup", recommendation: "The user lookup can return undefined; add a null check." });
  const co = f({ id: "2", source: "copilot", reviewer: "copilot", line: 12, summary: "user lookup may be undefined", recommendation: "Add a null check for the user lookup result." });

  test("same file, near lines and shared wording is one issue", () => {
    expect(sameIssue(cr, co)).toBe(true);
  });

  test("different file, far away without wording, the same reviewer or another workspace is not", () => {
    expect(sameIssue(cr, { ...co, file: "src/b.ts" })).toBe(false);
    expect(sameIssue(cr, { ...co, line: 200, summary: "rename the helper", recommendation: "unrelated advice about naming" })).toBe(false);
    expect(sameIssue(cr, { ...co, reviewer: cr.reviewer })).toBe(false);
    expect(sameIssue(cr, { ...co, ws: "other" })).toBe(false);
  });

  test("a far line needs more shared wording", () => {
    const far = { ...co, line: 60, summary: "user lookup", recommendation: "check things" };
    expect(sameIssue(cr, far)).toBe(false);
    expect(sameIssue(cr, { ...far, summary: cr.summary, recommendation: cr.recommendation })).toBe(true);
  });

  test("a shared dedupeKey or a link joins findings the text would not", () => {
    const a = f({ id: "x", reviewer: "a", line: 1, summary: "aaa bbb", recommendation: "ccc" });
    const b = f({ id: "y", reviewer: "b", line: 90, summary: "zzz yyy", recommendation: "www" });
    expect(clusters([a, b])).toHaveLength(2);
    expect(clusters([{ ...a, dedupeKey: "k" }, { ...b, dedupeKey: "k" }])).toHaveLength(1);
    expect(clusters([a, b], [{ kind: "finding-link", at: 1, ws: "w", ids: ["x", "y"], key: "k" }])).toHaveLength(1);
  });
});

describe("findingsStats", () => {
  const pair = (): Resolved[] => [
    { ...f({ id: "1", source: "coderabbit", reviewer: "coderabbitai[bot]", summary: "Missing null check on user lookup", recommendation: "add a null check for the user lookup" }), disposition: dis("1") },
    { ...f({ id: "2", source: "copilot", reviewer: "copilot", line: 11, summary: "user lookup may be undefined", recommendation: "add a null check for the user lookup" }), disposition: dis("2", { outcome: "not-actioned", reason: "duplicate", note: "same as the CodeRabbit one" }) },
    { ...f({ id: "3", source: "copilot", reviewer: "copilot", file: "src/z.ts", line: 3, summary: "rename the variable", recommendation: "use a clearer name" }), disposition: dis("3", { outcome: "not-actioned", reason: "nitpick-style", note: "naming is fine here" }) },
    f({ id: "4", source: "panel", reviewer: "tests", file: "src/q.ts", line: 8, summary: "no test for the empty case", recommendation: "add a test for the empty input" }),
    { ...f({ id: "5", source: "panel", reviewer: "tests", file: "src/q.ts", line: 40, summary: "other thing entirely", recommendation: "another matter" }), disposition: dis("5", { outcome: "not-actioned", reason: "needs-human", note: "needs the user to decide" }) },
  ];

  test("per source: shares of decided findings, open count, reasons", () => {
    const s = findingsStats(pair());
    const copilot = s.sources.find((r) => r.key === "copilot")!;
    expect(copilot).toMatchObject({ findings: 2, decided: 2, actioned: 0, notActioned: 2, noise: 2, pending: 0, byReason: { duplicate: 1, "nitpick-style": 1 } });
    expect(noiseRate(copilot)).toBe(100);
    const panel = s.sources.find((r) => r.key === "panel")!;
    // needs-human stays open and is no noise
    expect(panel).toMatchObject({ findings: 2, decided: 0, pending: 2, noise: 0 });
  });

  test("overlap: the pair counts for both sources, the rest are unique; the matrix counts findings", () => {
    const s = findingsStats(pair());
    expect(s.sources.find((r) => r.key === "coderabbit")).toMatchObject({ overlapping: 1, unique: 0, uniqueActioned: 0 });
    expect(s.sources.find((r) => r.key === "copilot")).toMatchObject({ overlapping: 1, unique: 1 });
    expect(s.crossSource).toBe(2);
    expect(s.matrix.sources).toEqual(["panel", "coderabbit", "copilot"]);
    expect(s.matrix.cells[1]).toEqual([0, 1, 1]);
    expect(s.matrix.cells[2]).toEqual([0, 1, 2]);
    expect(s.sets.find((x) => x.key === "coderabbit+copilot")?.issues).toBe(1);
    expect(s.reasons.find((r) => r.reason === "duplicate")?.n).toBe(1);
  });

  test("a bot reviewer row is its source; panel rows are per persona", () => {
    expect(findingsStats(pair()).reviewers.map((r) => r.key).toSorted()).toEqual(["coderabbit", "copilot", "tests"]);
  });

  test("an empty window has empty rows", () => {
    expect(findingsStats([])).toMatchObject({ total: 0, sources: [], crossSource: 0 });
  });
});

describe("store", () => {
  test("appends lines privately, reads them back and skips a damaged line", () => {
    const dir = join(mkdtempSync(join(tmpdir(), "findings-")), "findings");
    const store = fileFindingsStore(dir);
    store.append("ws/1", [f({ id: "a" }), dis("a")]);
    expect(store.read("ws/1")).toHaveLength(2);
    expect(statSync(join(dir, "ws_1.jsonl")).mode & 0o777).toBe(0o600);
    expect(store.all()).toHaveLength(2);
    expect(store.read("none")).toEqual([]);
    appendFileSync(join(dir, "ws_1.jsonl"), "not json\n");
    expect(store.read("ws/1")).toHaveLength(2);
    expect(readFileSync(join(dir, "ws_1.jsonl"), "utf8")).toContain('"recommendation":"r"');
  });

  test("a finding already stored is not appended again, so a re-ingest neither grows the file nor reopens it", () => {
    const store = fileFindingsStore(join(mkdtempSync(join(tmpdir(), "findings-")), "findings"));
    store.append("w", [f({ id: "a" }), f({ id: "b" })]);
    store.append("w", [dis("a"), f({ id: "a", at: 9 }), f({ id: "c" })]);
    store.append("w", [f({ id: "a", at: 10 }), f({ id: "c" })]);
    expect(store.read("w").map((r) => (r.kind === "finding" ? r.id : `d:${r.kind === "disposition" ? r.id : ""}`))).toEqual(["a", "b", "d:a", "c"]);
    expect(resolve(store.read("w")).findings.find((x) => x.id === "a")?.disposition?.outcome).toBe("actioned");
  });
});

describe("renderFindingsStats and jsonItems", () => {
  test("text shows sources, reviewers, matrix and reasons; empty says how to fill it", () => {
    const rows: Resolved[] = [
      { ...f({ id: "1", source: "coderabbit", reviewer: "c", summary: "null check missing", recommendation: "add a null check" }), disposition: dis("1") },
      { ...f({ id: "2", source: "copilot", reviewer: "p", line: 11, summary: "null check missing", recommendation: "add a null check" }), disposition: dis("2", { outcome: "not-actioned", reason: "duplicate", note: "same as the other one" }) },
    ];

    const text = renderFindingsStats(findingsStats(rows), 30);
    expect(text).toContain("By source");
    expect(text).toContain("Overlap");
    expect(text).toContain("coderabbit+copilot 1");
    expect(text).toContain("duplicate 1");
    expect(renderFindingsStats(findingsStats([]), 30)).toContain("No review findings");
  });

  test("jsonItems takes one object or an array and says what it got when it is not JSON", () => {
    expect(jsonItems('{"a":1}', "x")).toEqual([{ a: 1 }]);
    expect(jsonItems("[1,2]", "x")).toEqual([1, 2]);
    expect(() => jsonItems("{nope", "{}")).toThrow(/not valid JSON.*\{nope/);
    expect(() => jsonItems(undefined, "{}")).toThrow(/--items is required/);
  });
});

describe("panelRecords", () => {
  interface RawFinding {
    severity: string;
    category: string;
    file: string;
    line: number;
    summary: string;
    detail: string;
    suggestion: string;
  }

  const persona = (name: string, findings: RawFinding[]) => ({ file: name + ".json", text: JSON.stringify({ persona: name, inScope: true, findings }) });
  const fx = (o: Partial<RawFinding>): RawFinding => ({ severity: "change-requested", category: "authz", file: "src/a.ts", line: 4, summary: "missing check", detail: "FULL DETAIL of the problem", suggestion: "do this instead", ...o });

  test("keeps every finding with its full text and disposes of the dropped ones", () => {
    const outputs = [persona("persona-security", [fx({}), fx({ severity: "nit", line: 50 })]), persona("persona-readability", [fx({ severity: "nit", file: "src/b.ts", line: 9, summary: "rename" })]), persona("code-review", [fx({ line: 5 })])];
    const agg = aggregate({ outputs, copilot: JSON.stringify({ path: "src/a.ts", line: 50, body: "x" }), own: false });
    const recs = panelRecords(agg, outputs, { ws: "w", repo: "r", pr: 3, branch: "b", run: "run1" }, 100);
    const found = recs.filter((r): r is StoredFinding => r.kind === "finding");
    const disp = recs.filter((r): r is Disposition => r.kind === "disposition");
    expect(found).toHaveLength(4);
    expect(found.find((x) => x.reviewer === "security" && x.line === 4)).toMatchObject({ source: "panel", pr: 3, repo: "r", run: "run1", recommendation: "FULL DETAIL of the problem\n\nSuggestion: do this instead" });
    // the nit Copilot already covered, the style nit on someone else's code and the code-review duplicate are decided by the aggregate
    expect(disp.map((d) => [d.reason, d.by]).toSorted()).toEqual([["duplicate", "aggregate"], ["duplicate", "aggregate"], ["nitpick-style", "aggregate"]]);
    expect(resolve(recs).findings.filter((x) => !x.disposition)).toHaveLength(1);
  });

  test("CodeRabbit's CLI as a panel reviewer is its own source", () => {
    const outputs = [persona("coderabbit-cli", [fx({})])];
    const agg = aggregate({ outputs, copilot: "", own: true });
    expect(panelRecords(agg, outputs, { ws: "w" }, 1).filter((r): r is StoredFinding => r.kind === "finding")[0]?.source).toBe("coderabbit-cli");
  });
});
