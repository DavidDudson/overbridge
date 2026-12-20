/** The kinds of edit that go through `overbridge propose`: rules, docs, markdown and comments. Code does not. */
export const Kind = { Rules: "rules", Docs: "docs", Markdown: "markdown", Comments: "comments", Code: "code", Other: "other" } as const;

export type Kind = (typeof Kind)[keyof typeof Kind];
