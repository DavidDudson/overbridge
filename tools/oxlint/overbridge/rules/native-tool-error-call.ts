import { defineRule } from "@oxlint/plugins";

import { isObject, mentions, propertyOf } from "../shared/spec-nodes.ts";

/** Inside `toArgv`, every `{ why }` result carries `eg`, the working example call, so no refusal leaves the model guessing. */
export const nativeToolErrorCallRule = defineRule({
	meta: {
		type: "problem",
		docs: { description: "Argument errors must name a working call." },
		messages: { why: "This refusal has no working call: build it with bad(...) or include `eg` in the message." },
	},
	createOnce(context) {
		let inside = 0;

		return {
			FunctionDeclaration(node) {
				if (node.id?.name === "toArgv") inside++;
			},
			"FunctionDeclaration:exit"(node) {
				if (node.id?.name === "toArgv") inside--;
			},
			ObjectExpression(node) {
				if (inside === 0 || !isObject(node)) return;
				const why = propertyOf(node, "why");

				if (why !== undefined && !mentions(why, "eg")) context.report({ node, messageId: "why" });
			},
		};
	},
});
