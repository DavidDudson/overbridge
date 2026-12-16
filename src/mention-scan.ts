/** An issue or PR page on github.com, the only kind the mention scan (`silence refresh`, in Rust) can read. */
export const isGithubItem = (url: string): boolean => /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/(issues|pull)\/\d+$/.test(url);
