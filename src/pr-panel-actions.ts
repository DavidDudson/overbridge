/** `owner/name#n` as its parts, or undefined. */
export function parseRef(ref: string): { repo: string; number: number } | undefined {
  const m = /^([^/\s#]+\/[^/\s#]+)#(\d+)$/.exec(ref);

  return m ? { repo: m[1]!, number: Number(m[2]) } : undefined;
}
