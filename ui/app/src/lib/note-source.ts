import type { NoteDetail } from './api/notes.ts';

/** The whole text of a note, as the editor shows it and as it is saved. */
export function noteSource(note: Pick<NoteDetail, 'body' | 'raw_frontmatter'>): string {
	if (!note.raw_frontmatter) {
		return note.body;
	}
	return `---\n${note.raw_frontmatter}\n---\n${note.body}`;
}
