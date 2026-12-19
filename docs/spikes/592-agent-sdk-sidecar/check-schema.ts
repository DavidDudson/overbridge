// Validates every line of the recorded fixture against proto/schemas/chat-event.schema.json (and fails on any line
// the schema rejects): bun check-schema.ts
import { readFileSync } from "node:fs";
import Ajv2020 from "ajv/dist/2020";

const root = new URL("../../../", import.meta.url).pathname;
const schema = JSON.parse(readFileSync(`${root}proto/schemas/chat-event.schema.json`, "utf8"));
const validate = new Ajv2020({ strict: false }).compile(schema);
const lines = readFileSync(`${root}proto/fixtures/chat/session.jsonl`, "utf8").trim().split("\n");
let failed = 0;
for (const [index, line] of lines.entries()) {
  if (!validate(JSON.parse(line))) {
    failed += 1;
    console.error(`line ${index + 1}: ${JSON.stringify(validate.errors)}`);
  }
}
console.log(`${lines.length - failed} of ${lines.length} events match the schema`);
process.exit(failed === 0 ? 0 : 1);
