import { defineRule } from "@oxlint/plugins";

import { hasTrue, isObject, NUMERIC_NAMES, propertyOf, stringOf } from "../shared/spec-nodes.ts";

/** An id, a number or an hours window must accept a number as well as a string: `idWord(...)`, `numeric: true`, or a `number`/`list` flag. */
export const nativeToolArgKindRule = defineRule({
	meta: {
		type: "problem",
		docs: { description: "Numeric-looking tool arguments must accept numbers and numeric strings." },
		messages: {
			word: "'{{name}}' is an id or number an agent passes as a JSON number: declare it with idWord(...) (numeric) instead of word(...).",
			flag: "'{{name}}' is a number or list an agent passes unquoted: give the flag type \"number\" (hours, days, pr) or \"list\" instead of a plain string.",
			object: "'{{name}}' is an id or number an agent passes as a JSON number: add numeric: true.",
		},
	},
	createOnce(context) {
		return {
			CallExpression(node) {
				if (node.callee.type !== "Identifier") return;
				const name = stringOf(node.arguments[0]);

				if (name === undefined || !NUMERIC_NAMES.has(name)) return;

				if (node.callee.name === "word") context.report({ node, messageId: "word", data: { name } });

				if (node.callee.name === "flag") {
					const type = stringOf(node.arguments[2]);

					if (type !== "number" && type !== "list") context.report({ node, messageId: "flag", data: { name } });
				}
			},
			ObjectExpression(node) {
				if (!isObject(node)) return;
				const name = stringOf(propertyOf(node, "name"));

				if (name === undefined || !NUMERIC_NAMES.has(name) || propertyOf(node, "description") === undefined) return;

				if (!hasTrue(node, "numeric")) context.report({ node, messageId: "object", data: { name } });
			},
		};
	},
});
