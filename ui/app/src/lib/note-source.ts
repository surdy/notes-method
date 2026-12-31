import type { NoteDetail } from './api/notes.ts';

/** The whole text of a note, as the editor shows it and as it is saved. */
export function noteSource(note: Pick<NoteDetail, 'body' | 'raw_frontmatter'>): string {
	if (!note.raw_frontmatter) {
		return note.body;
	}
	return `---\n${note.raw_frontmatter}\n---\n${note.body}`;
}

const FRONTMATTER = /^---\n(?:([\s\S]*?)\n)?---(?:\n|$)/;

/** A text without what the daemon adds to it: two dates and the end of the last line. */
function asWritten(text: string, isCreatedAdded: boolean): string {
	const [frontmatter, lines = ''] = FRONTMATTER.exec(text) ?? [''];
	const added = isCreatedAdded ? /^(created|updated):/ : /^updated:/;
	const own = lines.split('\n').filter((line) => line !== '' && !added.test(line));
	return [...own, '---', text.slice(frontmatter.length).trimEnd()].join('\n');
}

/**
 * Whether `text` is what the daemon made this note from. If it also wrote the frontmatter in
 * another way, the answer is no: that must not be taken for a saved text.
 */
export function isSavedAs(
	text: string,
	note: Pick<NoteDetail, 'body' | 'raw_frontmatter'>
): boolean {
	const isCreatedAdded = !/^created:/m.test(FRONTMATTER.exec(text)?.[1] ?? '');
	return asWritten(text, isCreatedAdded) === asWritten(noteSource(note), isCreatedAdded);
}

/**
 * Which line of `text` is this line of the file that the daemon has made from it. It writes the properties anew and changes the ends of
 * lines, but no line of the rest comes or goes, except for empty ones at the end. Null for a line of the properties, and if the file was
 * made from another text.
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
