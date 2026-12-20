/** The `ob` binary: `OVERBRIDGE_OB`, else `ob` on PATH. Throws when neither exists. */
export function obBinary(what: string): string {
  const ob = process.env.OVERBRIDGE_OB || Bun.which("ob");

  if (!ob) throw new Error(`${what}: the ob binary is not installed (set OVERBRIDGE_OB or put ob on PATH)`);

  return ob;
}
