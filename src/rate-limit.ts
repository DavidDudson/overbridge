/** What `gh` prints for a primary or secondary limit, and GraphQL's error type for one. */
const LIMITED = /api rate limit|secondary rate limit|rate limit exceeded|abuse detection|\bRATE_LIMITED\b/i;

export const isRateLimited = (text: string): boolean => LIMITED.test(text);
