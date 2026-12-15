/**
 * Records what the TypeScript probe, notification probe and mention scan print for fixed inputs into
 * `crates/ob-gh/tests/fixtures/prlist.json`, and what the full read of both lists builds from fixed GraphQL replies
 * (`tools/record-prlist-read.ts`) into `prlist-read.json`, which the Rust tests replay. Run: `bun tools/record-prlist-fixtures.ts`.
 * `test/prlist-fixtures.test.ts` fails when either file no longer matches what this code records.
 */
import { recordRead } from "./record-prlist-read";
import { judgeNotifs, type NotifState, watchedKeys } from "../src/notif-probe";
import { isGithubItem, mentionQuery, mentionsUser, parseMentionReply } from "../src/mention-scan";
import { combinedSignature, PROBE_QUERY, pageSizeFor, parseProbe } from "../src/prlist-probe";
import { searchQuery } from "../src/prs-refresh";
import { searchString } from "../src/review-batch";

const attempt = <T>(f: () => T) => {
  try {
    return { ok: f() };
  } catch (e) {
    return { error: e instanceof Error ? e.message : String(e) };
  }
};

const node = (url: string, updatedAt: string | null, state: string | null) => ({
  url,
  updatedAt,
  commits: { nodes: state === null ? [] : [{ commit: { statusCheckRollup: { state } } }] },
});

const search = (nodes: object[]) => JSON.stringify({ data: { search: { nodes } } });

const PROBES: [string, string][] = [
  ["two PRs", search([node("https://github.com/o/r/pull/2", "2026-03-02T00:00:00Z", "SUCCESS"), node("https://github.com/o/r/pull/1", "2026-03-01T00:00:00Z", "PENDING")])],
  ["no rollup", search([node("https://github.com/o/r/pull/3", "2026-03-02T00:00:00Z", null), { url: "https://github.com/o/r/pull/4" }])],
  ["not PRs", search([{}, { updatedAt: "x" }])],
  ["empty", search([])],
  ["errors", JSON.stringify({ errors: [{ message: "Bad credentials" }] })],
  ["no data", JSON.stringify({ data: {} })],
  ["search null", JSON.stringify({ data: { search: null }, errors: [{ message: "boom" }] })],
];

const probes = PROBES.map(([name, reply]) => ({ name, reply, expected: attempt(() => parseProbe(reply)) }));

const reply = (status: number, headers: [string, string][], body: string) => ({ status, headers, body });

const stdoutOf = (r: { status: number; headers: [string, string][]; body: string }) => `HTTP/2.0 ${r.status} X\r\n${r.headers.map(([k, v]) => `${k}: ${v}\r\n`).join("")}\r\n${r.body}`;

const note = (repo: string, n: number, at: string | null, kind = "pulls") => ({ updated_at: at, subject: { url: `https://api.github.com/repos/${repo}/${kind}/${n}` }, repository: { full_name: repo } });

const state = (over: Partial<NotifState> = {}): NotifState => ({ nextAt: 0, retryAt: 0, realAt: 5, seen: {}, ...over });

interface NotifCase { name: string; state: NotifState; watched: string[]; now: number; reply: ReturnType<typeof reply> }

const full = Array.from({ length: 50 }, (_, i) => note("o/other", i + 1, "2026-03-01T00:00:00Z"));
const W = ["o/r#1", "o/r#2"];

const NOTIFS: NotifCase[] = [
  { name: "304 default interval", state: state({ etag: '"a"', seen: { "o/r#1": "2026-03-01T00:00:00Z", "z/gone#9": "2026-01-01T00:00:00Z" } }), watched: W, now: 1000, reply: reply(304, [], "") },
  { name: "304 named interval", state: state(), watched: W, now: 1000, reply: reply(304, [["X-Poll-Interval", "120"]], "") },
  { name: "304 capped interval", state: state(), watched: W, now: 1000, reply: reply(304, [["x-poll-interval", "9999"]], "") },
  { name: "304 bad interval", state: state(), watched: W, now: 1000, reply: reply(304, [["x-poll-interval", "soon"]], "") },
  { name: "200 new notification", state: state(), watched: W, now: 1000, reply: reply(200, [["ETag", '"b"'], ["Last-Modified", "Tue, 03 Mar 2026 00:00:00 GMT"], ["x-poll-interval", "30"]], JSON.stringify([note("O/R", 2, "2026-03-03T00:00:00Z"), note("o/r", 2, "2026-03-04T00:00:00Z"), note("o/r", 1, "2026-03-02T00:00:00Z")])) },
  { name: "200 already seen", state: state({ seen: { "o/r#1": "2026-03-02T00:00:00Z" } }), watched: W, now: 1000, reply: reply(200, [["etag", '"c"']], JSON.stringify([note("o/r", 1, "2026-03-02T00:00:00Z")])) },
  { name: "200 newer than seen", state: state({ seen: { "o/r#1": "2026-03-02T00:00:00Z" } }), watched: W, now: 1000, reply: reply(200, [], JSON.stringify([note("o/r", 1, "2026-03-05T00:00:00Z")])) },
  { name: "200 unwatched and issues", state: state({ etag: '"old"' }), watched: W, now: 1000, reply: reply(200, [], JSON.stringify([note("o/r", 7, "2026-03-02T00:00:00Z"), note("o/r", 1, "2026-03-02T00:00:00Z", "issues"), { updated_at: "x" }, 3, { subject: { url: "u" }, repository: {} }])) },
  { name: "200 no update time", state: state(), watched: W, now: 1000, reply: reply(200, [], JSON.stringify([note("o/r", 1, null)])) },
  { name: "200 full page", state: state(), watched: W, now: 1000, reply: reply(200, [], JSON.stringify(full)) },
  { name: "200 not a list", state: state(), watched: W, now: 1000, reply: reply(200, [], "{}") },
  { name: "200 not json", state: state(), watched: W, now: 1000, reply: reply(200, [], "<html>") },
  { name: "403", state: state(), watched: W, now: 1000, reply: reply(403, [], "{}") },
];

const verdicts = NOTIFS.map((c) => ({ ...c, expected: judgeNotifs({ ok: true, code: 0, stdout: stdoutOf(c.reply), stderr: "" }, c.state, new Set(c.watched), c.now) }));

const WATCH_URLS = ["https://github.com/O/R/pull/1", "https://github.com/o/r/pull/2/files", "https://github.com/o/r/issues/3", "https://example.com/o/r/pull/4", "https://github.com/a/b/pull/x", "https://github.com/a/b/pull/12"];

const watched = { urls: WATCH_URLS, expected: [...watchedKeys(WATCH_URLS)] };

const kelvin = String.fromCodePoint(0x212a);

const MENTIONS: [string, string, string][] = [
  ["hi @Me thanks", "me", "an at-sign mention"],
  ["@me", "me", "the whole body"],
  ["mail me@me.com", "me", "an email"],
  ["see @me, ok", "me", "before a comma"],
  ["@mext and @me-too", "me", "longer handles"],
  ["x@me", "me", "glued to a word"],
  ["a/@me", "me", "after a slash"],
  ["a.@me", "me", "after a dot"],
  ["a-@me", "me", "after a dash"],
  ["(@ME)", "me", "in brackets, any case"],
  ["line\n@me\nnext", "me", "on its own line"],
  ["@me_2", "me", "an underscore after"],
  ["@me.", "me", "a dot after"],
  ["@@me", "me", "a doubled at"],
  ["é@me", "me", "after an accent"],
  ["@kelvin", kelvin + "elvin", "a Kelvin sign is not a k"],
  ["@a.b+c", "a.b+c", "a login with regex marks"],
  ["", "me", "nothing"],
];

const mentions = MENTIONS.map(([body, login, name]) => ({ name, body, login, expected: mentionsUser(body, login) }));

const comment = (login: string | null, body: string, createdAt: string, publishedAt: string | null = null) => ({ author: login === null ? null : { login }, body, createdAt, publishedAt });

const U = ["https://github.com/o/r/pull/1", "https://github.com/o/r/issues/2", "https://github.com/o/r/pull/3", "https://github.com/o/r/pull/4"];

const DATA = {
  m0: { comments: { nodes: [comment("bob", "ping @me", "2026-03-01T00:00:00Z"), comment("me", "@me myself", "2026-03-09T00:00:00Z"), comment("bob", "later @Me", "2026-03-02T00:00:00Z")] }, reviews: { nodes: [{ ...comment("cr", "review for @me", "2026-03-03T00:00:00Z", "2026-03-06T00:00:00Z"), comments: { nodes: [comment("cr", "@me inline", "2026-03-04T00:00:00Z")] } }, { ...comment("cr", "@me pending", "2026-03-10T00:00:00Z"), comments: { nodes: [] } }] } },
  m1: { comments: { nodes: [comment("bob", "nothing here", "2026-03-01T00:00:00Z")] } },
  m2: null,
  m3: { comments: { nodes: [comment(null, "ghost @me", "2026-03-05T00:00:00Z"), comment("bob", "@me", "")] } },
};

const MENTION_REPLIES: [string, string][] = [
  ["mixed", JSON.stringify({ data: DATA })],
  ["errors and data", JSON.stringify({ data: DATA, errors: [{ message: "Could not resolve" }] })],
  ["errors only", JSON.stringify({ errors: [{ message: "Bad credentials" }] })],
  ["empty errors", JSON.stringify({ errors: [] })],
  ["null data", JSON.stringify({ data: null })],
];

const mentionReplies = MENTION_REPLIES.map(([name, text]) => ({ name, reply: text, urls: U, me: "me", expected: attempt(() => [...parseMentionReply(text, U, "me")]) }));

const github = ["https://github.com/o/r/pull/1", "https://github.com/o/r/issues/22", "https://github.com/o/r/pull/1/files", "https://github.com/o/r", "http://github.com/o/r/pull/1", "https://github.com/o.x/r_y-z/pull/1", "https://github.com/o/r/pull/x", "https://github.com/o/r/discussions/1", "https://github.com/o//pull/1"].map((url) => ({ url, expected: isGithubItem(url) }));

const text = {
  probeQuery: PROBE_QUERY,
  mentionQuery: [1, 2, 3].map((n) => ({ count: n, expected: mentionQuery(n) })),
  searchQuery: [[], ["a"], ["a", "b"]].map((orgs) => ({ orgs, expected: searchQuery(orgs) })),
  searchString: [["me", undefined], ["me", "acme"]].map(([login, org]) => ({ login, org: org ?? null, expected: searchString(login ?? "", org) })),
  pageSizes: [0, 1, 20, 95, 96, 100, 500].map((count) => ({ count, expected: pageSizeFor(count) })),
  combined: combinedSignature([{ signature: "a", count: 1 }, { signature: "b\nc", count: 2 }]),
};

export const FIXTURE = import.meta.dir + "/../crates/ob-gh/tests/fixtures/prlist.json";

export const READ_FIXTURE = import.meta.dir + "/../crates/ob-gh/tests/fixtures/prlist-read.json";

/** What `prlist.json` holds. */
export const record = () => ({ probes, verdicts, watched, mentions, mentionReplies, github, text });

/** What `prlist-read.json` holds. */
export const recordReads = recordRead;

const text1 = (value: unknown) => JSON.stringify(value, null, 1) + "\n";

if (import.meta.main) {
  await Bun.write(FIXTURE, text1(record()));
  await Bun.write(READ_FIXTURE, text1(await recordReads()));

  console.log("wrote", FIXTURE, probes.length, "probes", verdicts.length, "verdicts", mentionReplies.length, "mention replies");
  console.log("wrote", READ_FIXTURE);
}
