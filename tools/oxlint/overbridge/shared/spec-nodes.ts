/** Argument names an agent passes as a number or a list, so the table must accept both shapes for them. */
export const NUMERIC_NAMES: ReadonlySet<string> = new Set(["id", "ids", "numbers", "number", "pr", "hours", "days", "limit", "count"]);

interface NodeLike {
	type: string;
}

interface LiteralLike extends NodeLike {
	type: "Literal";
	value: unknown;
}

interface PropertyLike extends NodeLike {
	type: "Property";
	key: NodeLike & { name?: string; value?: unknown };
	value: NodeLike;
}

interface ObjectLike extends NodeLike {
	type: "ObjectExpression";
	properties: NodeLike[];
}

const isLiteral = (n: NodeLike | undefined): n is LiteralLike => n?.type === "Literal";

/** The string a literal holds, else undefined. */
export function stringOf(n: NodeLike | undefined): string | undefined {
	if (!isLiteral(n)) return undefined;
	const v = n.value;

	return typeof v === "string" ? v : undefined;
}

export const isObject = (n: NodeLike | undefined): n is ObjectLike => n?.type === "ObjectExpression";

/** The value node of property `name` in an object literal. */
export function propertyOf(o: ObjectLike, name: string): NodeLike | undefined {
	for (const p of o.properties) {
		if (p.type !== "Property") continue;
		const prop = p as PropertyLike;

		if (prop.key.name === name || prop.key.value === name) return prop.value;
	}

	return undefined;
}

/** Whether property `name` is present, or true when `wanted` is given as `true`. */
export function hasTrue(o: ObjectLike, name: string): boolean {
	const v = propertyOf(o, name);

	return isLiteral(v) && v.value === true;
}

/** Whether any node under `root` is the identifier `name`. */
export function mentions(root: unknown, name: string): boolean {
	if (Array.isArray(root)) return root.some((x) => mentions(x, name));
	if (root === null || typeof root !== "object") return false;
	const n = root as { type?: string; name?: string };

	if (n.type === "Identifier" && n.name === name) return true;

	return Object.entries(n).some(([key, v]) => key !== "parent" && key !== "loc" && key !== "range" && mentions(v, name));
}
