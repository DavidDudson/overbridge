import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { FIXTURES_DIR, mcpTable } from "./proto-fixtures";

// Regenerates proto/mcp-tools.json, the tool table the Rust MCP server embeds, from src/native-tools.ts. The fixture folders under proto/fixtures are frozen and edited by hand.
writeFileSync(join(FIXTURES_DIR, "..", "mcp-tools.json"), JSON.stringify(mcpTable(), null, 2) + "\n");

console.log("recorded proto/mcp-tools.json");
