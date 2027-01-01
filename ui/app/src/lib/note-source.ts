import type { NoteDetail } from './api/notes.ts';

type Source = Pick<NoteDetail, 'body' | 'raw_frontmatter' | 'before_body'>;

/** The whole text of a note, as it is in the file. An older daemon only tells what is in the properties, and not how they are written. */
export function noteSource(note: Source): string {
	if (note.before_body !== undefined) {
		return note.before_body + note.body;
	}
	if (!note.raw_frontmatter) {
		return note.body;
	}
	return `---\n${note.raw_frontmatter}\n---\n${note.body}`;
}

const FRONTMATTER = /^---\n(?:([\s\S]*?)\n)?---(?:\n|$)/;

/** With the lines as the editor has them. */
export const linesAsHere = (file: string) => file.replace(/^\uFEFF+/, '').replace(/\r\n?/g, '\n');

/**
 * Without the spaces and tabs at the end. In YAML only these two are space. `trimEnd` and `\s` also take a no-break space and the like,
 * which are letters like all others there, so that `updated` with one behind it is another name.
 */
const withoutSpaces = (text: string) => text.replace(/(?<![ \t])[ \t]+$/, '');

/** A text without what an older daemon adds to it: two dates and the end of the last line. */
function asWritten(text: string, isCreatedAdded: boolean): string {
	const [frontmatter, lines = ''] = FRONTMATTER.exec(text) ?? [''];
	const added = isCreatedAdded ? /^(created|updated):/ : /^updated:/;
	const own = lines.split('\n').filter((line) => line !== '' && !added.test(line));
	return [...own, '---', text.slice(frontmatter.length).replace(/(?<![ \t\r\n])[ \t\r\n]+$/, '')].join('\n');
}

const IN_FILE = /^\uFEFF*---\r*\n(?:[^]*?\n)??---\r*(?:\n|$)/;
const TIME = /^\d{4}-\d\d-\d\d \d\d:\d\d$/;

const QUOTED = /"(?:[^"\\]|\\.)*"|'(?:[^']|'')*'/.source;
/** A name and its colon. One in quotes with a `\` in it can be another name than it looks like. */
const NAME = /^(?:(?:"([^"\\]*)"|'([^']*)')[ \t]*|([^ \t\-?:,[\]{}#&*!|>'"%@`](?:[^:#]|:(?=[^ \t])|(?<=[^ \t])#)*)):(?=[ \t]|$)/;
/** A comment with the spaces before it. It is only looked for where these start, so that many of them take no time. */
const COMMENT_BEHIND = /(?<![ \t])[ \t]+#.*$/;
/** Signs that end a line for some programs and not for others, and a byte order mark that some skip at the start of a line. */
const NOT_SURE = /[\r\u0085\u2028\u2029]|^ *\uFEFF/;
/** All texts in quotes. What is not closed goes up to the end. */
const ALL_QUOTED = /"(?:[^"\\]|\\.)*("?)|'(?:[^']|'')*('?)/g;
const COMMENT = /^(?:[ \t]+#.*|[ \t]*)$/;

/** Whether a value, or a part of one, ends on its line for sure. What starts with a quote or a bracket can go on, also at the start of a line. */
function endsHere(value: string): boolean {
	const own = value.replace(/^(?:[!&][^ \t]*(?:[ \t]+|$))*/, '');
	const quoted = new RegExp(`^(?:${QUOTED})`).exec(own);
	if (quoted) return COMMENT.test(own.slice(quoted[0].length));
	if (/^["']/.test(own)) return false;
	if (!/^[[{]/.test(own)) return true;
	const unquoted = own.replace(ALL_QUOTED, (_, double, single) => (double || single ? '' : '"'));
	const bare = withoutSpaces(unquoted.replace(COMMENT_BEHIND, ''));
	if (!/^[[{].*[\]}]$/.test(bare) || /["'#]/.test(bare)) return false;
	return bare.split(/[[{]/).length === bare.split(/[\]}]/).length;
}

/** The properties of a note by name, each with the number of its line, and what is before each name. Null if that is not sure. */
function namesOf(lines: string[]): { names: Map<string, number>; indent: string } | null {
	const names = new Map<string, number>();
	let indent: string | null = null;
	/** How far in the lines of a text below `|` or `>` are at least, as long as it goes on. */
	let block: number | null = null;
	for (const [number, line] of lines.entries()) {
		const spaces = /^ */.exec(line)![0];
		if (/^[ \t]*$/.test(line)) continue;
		if (block !== null && spaces.length > block) continue;
		block = null;
		if (line[spaces.length] === '#') continue;
		if (/[\t\r]/.test(line[spaces.length])) return null;
		indent ??= spaces;
		let rest = line.slice(spaces.length);
		let column = spaces.length;
		if (spaces === indent && !/^-(?:[ \t]|$)/.test(rest)) {
			const name = NAME.exec(rest);
			const text = name?.[1] ?? name?.[2] ?? (name?.[3] && withoutSpaces(name[3]));
			if (text === undefined || text === '<<' || names.has(text)) return null;
			names.set(text, number);
		} else if (names.size === 0) {
			return null;
		}
		for (let part; (part = /^-(?:[ \t]+|$)/.exec(rest) ?? NAME.exec(rest)); ) {
			const isName = part[0].endsWith(':');
			const after = rest.slice(part[0].length);
			if (!isName && after === '') break;
			column = line.length - rest.length;
			rest = isName ? after.replace(/^[ \t]+/, '') : after;
		}
		if (/^\?(?:[ \t]|$)/.test(rest)) return null;
		const header = /^(?:[!&][^ \t]*[ \t]+)*[|>]([^#]*)(?:[ \t]#.*)?$/.exec(rest);
		if (header) {
			// With a `+`, what is added below becomes a part of the text.
			if (header[1].includes('+')) return null;
			block = column;
		} else if (!endsHere(rest)) {
			return null;
		}
	}
	return { names, indent: indent ?? '' };
}

/** What is before and behind the time in the line of a date, as the daemon writes it. Null if it leaves such a line alone, or if that is not sure. */
function aroundTime(line: string): [string, string] | null {
	const [, name, space, value] = /^(.*?:)([ \t]*)(.*)$/.exec(line)!;
	if (value === '' || value.startsWith('#')) return [`${name} `, space + value];
	const quoted = new RegExp(`^(?:${QUOTED})`).exec(value)?.[0];
	if (quoted) return [name + space + quoted[0], quoted[0] + value.slice(quoted.length)];
	if (/^[*|>&![{"'%@`]/.test(value)) return null;
	const plain = withoutSpaces(value.replace(COMMENT_BEHIND, ''));
	return [name + space, value.slice(plain.length)];
}

/**
 * What the daemon makes of a text, in parts between which it writes the time: it sets `updated`, and adds what is missing to the end of
 * the properties. Null if that is not sure, as with a name that could also be a line of a longer text. The app cannot read all YAML.
 */
function aroundDates(text: string): string[] | null {
	const above = IN_FILE.exec(text)?.[0];
	if (above === undefined) return null;
	const lines = above.match(/[^\n]*\n|[^\n]+$/g)!;
	const split = lines.slice(1, -1).map((line) => /^([^]*?)(\r?\n)$/.exec(line)!.slice(1));
	if (split.some(([line]) => NOT_SURE.test(line))) return null;
	const found = namesOf(split.map(([line]) => line));
	if (!found) return null;
	const { names, indent } = found;
	const updated = names.get('updated');
	const written = (from: number, to?: number) => lines.slice(1, -1).slice(from, to).join('');
	const parts = [lines[0]];
	if (updated === undefined) {
		parts[0] += written(0);
	} else {
		const next = split.slice(updated + 1).find(([line]) => !/^[ \t]*(?:#.*)?$/.test(line))?.[0];
		// Its value goes on, or is a list.
		if (next !== undefined && (/^ */.exec(next)![0].length > indent.length || /^ *-(?:[ \t]|$)/.test(next))) return null;
		const around = aroundTime(split[updated][0]);
		if (around === null) return null;
		parts[0] += written(0, updated) + around[0];
		parts.push(around[1] + split[updated][1] + written(updated + 1));
	}
	const end = lines.at(-2)!.endsWith('\r\n') ? '\r\n' : '\n';
	for (const name of ['created', 'updated']) {
		if (names.has(name)) continue;
		parts[parts.length - 1] += `${indent}${name}: `;
		parts.push(end);
	}
	parts[parts.length - 1] += lines.at(-1) + text.slice(above.length);
	return parts;
}

/** Whether a file is this text, or this text with its dates. */
function isDated(text: string, file: string): boolean {
	if (text === file) return true;
	const parts = aroundDates(text);
	if (!parts) return false;
	const time = file.slice(parts[0].length).slice(0, '2026-01-01 10:00'.length);
	return TIME.test(time) && parts.join(time) === file;
}

/**
 * Whether `text` is what the daemon made this note from. If anything else is different, such as the end of a line, or if that is not
 * sure, the answer is no: a change by others must not be taken for a saved text, as the next save would overwrite it.
 */
export function isSavedAs(text: string, note: Source): boolean {
	if (note.before_body !== undefined) return isDated(text, noteSource(note));
	const own = linesAsHere(text);
	const isCreatedAdded = !(FRONTMATTER.exec(own)?.[1] ?? '').split('\n').some((line) => line.startsWith('created:'));
	return asWritten(own, isCreatedAdded) === asWritten(linesAsHere(noteSource(note)), isCreatedAdded);
}

/**
 * Which line of `text` is this line of the file that the daemon has made from it, both with the lines of the editor. It can add dates to
 * the properties. An older one writes them anew and changes the ends of lines, but no line of the rest comes or goes, except for empty
 * ones at the end. Null for a line of the properties, and if the file was made from another text.
 */
export function lineBefore(text: string, file: string, line: number): number | null {
	const [own, saved] = [text, file].map((it) => {
		const properties = FRONTMATTER.exec(it)?.[0] ?? '';
		const lines = it.slice(properties.length).split('\n').map((line) => line.replace(/[ \t\r]+$/, ''));
		return { above: properties.split('\n').length - 1, text: lines.join('\n').replace(/\n+$/, '') };
	});
	const below = line - saved.above;
	if (own.text !== saved.text || below < 1 || below > own.text.split('\n').length) return null;
	return own.above + below;
}
