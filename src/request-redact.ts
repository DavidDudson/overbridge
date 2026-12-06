// Output of a requested command, made safe to store and hand back to the agent. Imports nothing.

const ANSI = /\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])/g;
const CONTROL = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g;
const VALUE = String.raw`"[^"]*"|'[^']*'|[^\s'",;]+`;

const SECRETS: readonly [RegExp, string][] = [
  [/-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)/g, "[private key redacted]"],
  [/\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b/g, "***"],
  [/\bgithub_pat_[A-Za-z0-9_]{20,}\b/g, "***"],
  [/\bglpat-[\w-]{16,}/g, "***"],
  [/\bsk-[A-Za-z0-9_-]{16,}/g, "***"],
  [/\bxox[abprs]-[A-Za-z0-9-]{10,}/g, "***"],
  [/\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/g, "***"],
  [/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g, "***"],
  // https://user:pw@host
  [/(\b[a-z][a-z0-9+.-]{0,15}:\/\/)[^/\s@'"]+@/gi, "$1***@"],
  [/(authorization:?\s*)(?:(?:bearer|basic|token)\s+)?[^\s'"]+/gi, "$1***"],
  [/\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{8,}/gi, "$1 ***"],
  // NAME=value or NAME: value where the name says secret
  [new RegExp(String.raw`\b([A-Za-z_][\w.-]*(?:token|secret|passw(?:or)?d|api[_-]?key|private[_-]?key|credential|auth)[\w.-]*)(\s*[=:]\s*)(?:${VALUE})`, "gi"), "$1$2***"],
];

/**
 * `text` with terminal escapes and control characters removed and what looks like a secret blanked: private keys, well-known
 * token shapes, URL credentials, `Authorization`/`Bearer` values and the value after a name that says token, secret, password,
 * key or credential. Best effort, by pattern: a secret in a shape none of these knows is kept, which is why a request's argv is
 * checked against a deny list before it runs and its output is only ever shown to the workspace that asked.
 */
export function redactOutput(text: string): string {
  return SECRETS.reduce((out, [re, to]) => out.replace(re, to), text.replace(ANSI, "").replace(CONTROL, ""));
}
