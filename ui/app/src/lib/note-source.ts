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

/** A text without what an older daemon adds to it: two dates and the end of the last line. */
function asWritten(text: string, isCreatedAdded: boolean): string {
	const [frontmatter, lines = ''] = FRONTMATTER.exec(text) ?? [''];
	const added = isCreatedAdded ? /^(created|updated):/ : /^updated:/;
	const own = lines.split('\n').filter((line) => line !== '' && !added.test(line));
	return [...own, '---', text.slice(frontmatter.length).trimEnd()].join('\n');
}

const IN_FILE = /^\uFEFF*---\r*\n(?:[^]*?\n)??---\r*(?:\n|$)/;
const TIME = /\d{4}-\d\d-\d\d \d\d:\d\d/;

/** The lines of the properties, with their fences and endings, and the rest. */
function parts(file: string): [string[], string] {
	const above = IN_FILE.exec(file)?.[0] ?? '';
	return [above.match(/[^\n]*\n|[^\n]+$/g) ?? [], file.slice(above.length)];
}

/** The name and the indent of a line that has a date. */
const dateOf = (line: string) => /^(\s*)(["']?)(created|updated)\2\s*:/.exec(line)?.filter((_, at) => at === 1 || at === 3).join('');

/** Whether the daemon has only set the time in this line. */
function isStamped(line: string, saved: string): boolean {
	const time = TIME.exec(saved);
	if (!time || !dateOf(line)?.endsWith('updated') || dateOf(line) !== dateOf(saved)) return false;
	const [before, behind] = [saved.slice(0, time.index).trimEnd(), saved.slice(time.index + time[0].length)];
	return line.length >= before.length + behind.length && line.startsWith(before) && line.endsWith(behind);
}

/** Whether a file is this text with its dates. The daemon sets `updated`, and adds what is missing to the end of the properties. */
function isDated(text: string, file: string): boolean {
	const [[own, body], [saved, savedBody]] = [parts(text), parts(file)];
	if (body !== savedBody) return false;
	const added = saved.length - own.length;
	// Without properties there are no dates.
	if (added < 0 || own.length === 0) return text === file;
	const end = own.length - 1;
	const names = [...own, ...saved.slice(end, end + added)].map(dateOf);
	const isNew = (line: string) => names.filter((name) => name !== undefined && name === dateOf(line)).length === 1;
	return (
		own.every((line, at) => {
			const now = saved[at < end ? at : at + added];
			return line === now || isStamped(line, now);
		}) && saved.slice(end, end + added).every((line) => isNew(line) && TIME.test(line))
	);
}

/**
 * Whether `text` is what the daemon made this note from. If anything else is different, such as the end of a line, the answer is no:
 * that must not be taken for a saved text.
 */
export function isSavedAs(text: string, note: Source): boolean {
	if (note.before_body !== undefined) return isDated(text, noteSource(note));
	const own = linesAsHere(text);
	const isCreatedAdded = !/^created:/m.test(FRONTMATTER.exec(own)?.[1] ?? '');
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
