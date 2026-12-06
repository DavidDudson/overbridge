import { eslintCompatPlugin } from "@oxlint/plugins";

import { nativeToolArgKindRule } from "./rules/native-tool-arg-kind.ts";
import { nativeToolErrorCallRule } from "./rules/native-tool-error-call.ts";
import { nativeToolExampleRule } from "./rules/native-tool-example.ts";

/**
 * Rules for the conventions of `src/native-tools.ts`, the table behind the overbridge MCP tools. They are scoped to that file in
 * `oxlint.config.ts`; `test/oxlint-overbridge.test.ts` runs them over fixtures.
 */
const overbridgePlugin = eslintCompatPlugin({
	meta: { name: "overbridge" },
	rules: {
		"native-tool-arg-kind": nativeToolArgKindRule,
		"native-tool-error-call": nativeToolErrorCallRule,
		"native-tool-example": nativeToolExampleRule,
	},
});

export default overbridgePlugin;
