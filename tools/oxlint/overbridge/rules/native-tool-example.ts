import { defineRule } from "@oxlint/plugins";

import { hasTrue, isObject, propertyOf, stringOf } from "../shared/spec-nodes.ts";

/** A number or list argument is the easiest to get wrong, so it carries a working example for its description and for errors. */
export const nativeToolExampleRule = defineRule({
	meta: {
		type: "problem",
		docs: { description: "Number and list tool arguments must carry an example." },
		messages: {
			flag: "'{{name}}' is a {{type}} flag: pass a working example as the fourth argument of flag(...).",
			object: "'{{name}}' takes several words: add an example: [...] so the schema and errors show a working call.",
		},
	},
	createOnce(context) {
		return {
			CallExpression(node) {
				if (node.callee.type !== "Identifier" || node.callee.name !== "flag") return;
				const type = stringOf(node.arguments[2]);

				if ((type === "number" || type === "list") && node.arguments.length < 4) context.report({ node, messageId: "flag", data: { name: stringOf(node.arguments[0]) ?? "?", type } });
			},
			ObjectExpression(node) {
				if (!isObject(node) || propertyOf(node, "description") === undefined || !hasTrue(node, "rest")) return;

				if (propertyOf(node, "example") === undefined) context.report({ node, messageId: "object", data: { name: stringOf(propertyOf(node, "name")) ?? "?" } });
			},
		};
	},
});
