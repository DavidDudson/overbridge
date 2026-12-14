/**
 * Idle resident memory of an MCP stdio server: starts each command, performs the handshake and a tool listing, then reads
 * VmRSS from /proc once it is idle. Linux only.
 *
 *   bun tools/mcp-rss.ts "bun src/cli.ts mcp" "target/release/ob-mcp"
 *
 * Prints one JSON object: command → idle RSS in KiB.
 */
import { readFileSync } from "node:fs";

const rssKiB = (pid: number): number => {
  const m = /^VmRSS:\s+(\d+) kB/m.exec(readFileSync(`/proc/${pid}/status`, "utf8"));

  if (!m) throw new Error(`no VmRSS for ${pid}`);

  return Number(m[1]);
};

interface JsonRpcRequest {
  readonly jsonrpc: "2.0";
  readonly id: number;
  readonly method: string;
  readonly params?: { readonly protocolVersion: string };
}

async function measure(command: string): Promise<number> {
  const p = Bun.spawn({ cmd: ["sh", "-c", "exec " + command], stdin: "pipe", stdout: "pipe", stderr: "ignore", env: { ...process.env, OVERBRIDGE_NAME: "mcp-rss" } });
  const reader = p.stdout.getReader();
  let seen = "";

  const send = (req: JsonRpcRequest) => p.stdin.write(JSON.stringify(req) + "\n");

  const until = async (id: number) => {
    while (!seen.includes(`"id":${id},`)) {
      const { value, done } = await reader.read();

      if (done) throw new Error(`${command} exited before answering ${id}`);
      seen += new TextDecoder().decode(value);
    }
  };

  send({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2024-11-05" } });
  await until(1);
  send({ jsonrpc: "2.0", id: 2, method: "tools/list" });
  await until(2);
  await Bun.sleep(500);

  const kib = rssKiB(p.pid);

  p.stdin.end();
  await p.exited;

  return kib;
}

const out: Record<string, number> = {};

for (const command of process.argv.slice(2)) out[command] = await measure(command);

console.log(JSON.stringify(out, null, 2));
