// Maps one Claude Code stream-json message (the Agent SDK's SDKMessage and `claude -p --output-format stream-json`
// print the same objects) to the language-neutral ChatEvent of proto/schemas/chat-event.schema.json.

export type ChatEvent = { type: string; [key: string]: unknown };

type Json = Record<string, unknown>;

const isObject = (value: unknown): value is Json => typeof value === "object" && value !== null;
const asList = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const asText = (value: unknown): string => (typeof value === "string" ? value : "");

// A tool result's content is a string or a list of blocks; the schema carries text only.
function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  return asList(content)
    .map((block) => (isObject(block) ? asText(block.text) : ""))
    .join("");
}

function fromAssistantBlocks(messageId: string, blocks: unknown[]): ChatEvent[] {
  const events: ChatEvent[] = [];
  for (const block of blocks) {
    if (!isObject(block)) continue;
    if (block.type === "text") events.push({ type: "text", message_id: messageId, text: asText(block.text) });
    else if (block.type === "thinking")
      events.push({ type: "thinking", message_id: messageId, text: asText(block.thinking) });
    else if (block.type === "tool_use")
      events.push({ type: "tool_use", id: asText(block.id), name: asText(block.name), input: block.input ?? {} });
  }
  return events;
}

export function toChatEvents(message: Json): ChatEvent[] {
  switch (message.type) {
    case "system":
      if (message.subtype === "hook_response")
        return [
          {
            type: "hook",
            hook_event: asText(message.hook_event),
            name: asText(message.hook_name),
            outcome: asText(message.outcome),
            exit_code: message.exit_code ?? null,
            output: asText(message.output),
          },
        ];
      if (message.subtype !== "init") return [];
      return [
        {
          type: "session_started",
          session_id: asText(message.session_id),
          cwd: asText(message.cwd),
          model: asText(message.model),
          permission_mode: asText(message.permissionMode),
          tools: asList(message.tools),
          mcp_servers: asList(message.mcp_servers),
          slash_commands: asList(message.slash_commands),
          plugins: asList(message.plugins),
        },
      ];
    case "stream_event": {
      const event = isObject(message.event) ? message.event : {};
      const delta = isObject(event.delta) ? event.delta : {};
      if (event.type === "content_block_delta" && delta.type === "text_delta")
        return [{ type: "text_delta", text: asText(delta.text) }];
      return [];
    }
    case "assistant": {
      const inner = isObject(message.message) ? message.message : {};
      return fromAssistantBlocks(asText(inner.id), asList(inner.content));
    }
    case "user": {
      const inner = isObject(message.message) ? message.message : {};
      const events: ChatEvent[] = [];
      for (const block of asList(inner.content)) {
        if (isObject(block) && block.type === "tool_result")
          events.push({
            type: "tool_result",
            tool_use_id: asText(block.tool_use_id),
            is_error: block.is_error === true,
            text: resultText(block.content),
          });
      }
      return events;
    }
    case "result": {
      const usage = isObject(message.usage) ? message.usage : {};
      return [
        {
          type: "turn_result",
          subtype: asText(message.subtype),
          is_error: message.is_error === true,
          duration_ms: message.duration_ms ?? 0,
          num_turns: message.num_turns ?? 0,
          total_cost_usd: message.total_cost_usd ?? 0,
          input_tokens: usage.input_tokens ?? 0,
          output_tokens: usage.output_tokens ?? 0,
        },
      ];
    }
    default:
      return [];
  }
}

// The host's own events: a tool needs a decision, or Claude asks the user questions (AskUserQuestion).
export function permissionEvent(requestId: string, tool: string, input: unknown): ChatEvent {
  if (tool === "AskUserQuestion") {
    const questions = isObject(input) ? asList(input.questions) : [];
    return { type: "question", request_id: requestId, questions };
  }
  return { type: "permission_request", request_id: requestId, tool, input: input ?? {} };
}
