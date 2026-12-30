// `bun run gen-types`: the schemas of web/openapi.json as TypeScript, in
// packages/iris-api/src/api-types.ts. Prints text, so it needs no TypeScript compiler API.
// It covers the shapes our own spec uses and throws on any other, rather than typing it loosely.

type Schema = Record<string, unknown> & {
	$ref?: string;
	type?: string | string[];
	enum?: (string | number | null)[];
	oneOf?: Schema[];
	allOf?: Schema[];
	items?: Schema;
	properties?: Record<string, Schema>;
	required?: string[];
	format?: string;
	description?: string;
	deprecated?: boolean;
};

// The last six are said in the comment, or have no effect on the type.
const KNOWN = new Set(
	'$ref type enum oneOf allOf items properties required format description deprecated minimum default discriminator'.split(' ')
);

const REF = '#/components/schemas/';
const SCALARS: Record<string, string> = { string: 'string', integer: 'number', number: 'number', boolean: 'boolean', null: 'null' };

const key = (name: string) => (/^[A-Za-z_$][\w$]*$/.test(name) ? name : JSON.stringify(name));

function comment(s: Schema, pad: string): string {
	const lines: string[] = [];
	if (s.format) lines.push(`Format: ${s.format}`);
	if (s.deprecated) lines.push('@deprecated');
	if (s.description) lines.push(...s.description.replaceAll('*/', '*\\/').split('\n'));
	if (!lines.length) return '';
	if (lines.length === 1) return `${pad}/** ${lines[0]} */\n`;
	return `${pad}/**\n${lines.map((l) => `${pad} * ${l}`.trimEnd()).join('\n')}\n${pad} */\n`;
}

function object(s: Schema, pad: string, at: string): string {
	const props = Object.entries(s.properties ?? {});
	if (!props.length) return 'Record<string, never>';
	const inner = `${pad}\t`;
	const body = props.map(([name, p]) => {
		const optional = s.required?.includes(name) ? '' : '?';
		return `${comment(p, inner)}${inner}${key(name)}${optional}: ${type(p, inner, `${at}.${name}`)};\n`;
	});
	return `{\n${body.join('')}${pad}}`;
}

function type(s: Schema, pad: string, at: string): string {
	for (const k of Object.keys(s)) if (!KNOWN.has(k)) throw new Error(`${at}: "${k}" is not handled by scripts/api-types.ts`);
	if (s.$ref) {
		if (!s.$ref.startsWith(REF)) throw new Error(`${at}: unexpected $ref ${s.$ref}`);
		return `components['schemas']['${s.$ref.slice(REF.length)}']`;
	}
	if (s.oneOf) return s.oneOf.map((o) => type(o, pad, at)).join(' | ');
	if (s.allOf) return s.allOf.map((o) => (o.oneOf ? `(${type(o, pad, at)})` : type(o, pad, at))).join(' & ');
	if (s.enum) return s.enum.map((v) => JSON.stringify(v)).join(' | ');
	if (s.type === undefined) throw new Error(`${at}: a schema without a type`);
	return [s.type]
		.flat()
		.map((t) => {
			if (t === 'object') return object(s, pad, at);
			if (t === 'array') {
				if (!s.items) throw new Error(`${at}: an array without items`);
				return `Array<${type(s.items, pad, `${at}[]`)}>`;
			}
			if (!(t in SCALARS)) throw new Error(`${at}: unknown type "${t}"`);
			return SCALARS[t];
		})
		.join(' | ');
}

const spec = await Bun.file(new URL('../openapi.json', import.meta.url)).json();
const schemas = Object.entries(spec.components.schemas as Record<string, Schema>);
const body = schemas.map(([name, s]) => `${comment(s, '\t\t')}\t\t${key(name)}: ${type(s, '\t\t', name)};\n`);
await Bun.write(
	new URL('../../packages/iris-api/src/api-types.ts', import.meta.url),
	`// Generated from web/openapi.json by web/scripts/api-types.ts: do not edit.\n\nexport interface components {\n\tschemas: {\n${body.join('')}\t};\n}\n`
);
console.log(`api types: ${schemas.length} schemas`);
