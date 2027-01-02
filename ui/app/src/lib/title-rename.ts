import { renameNote } from './api/notes.ts';
import { renameWhenSaved } from './open-editor.ts';
import { noteTexts } from './note-text.ts';

/**
 * Helpers for the title-header rename UX (issue #100).
 *
 * Kept as pure functions so they can be unit-tested without DOM/jsdom.
 */

import type { LinksAnswer, RenameNoteResponse } from './api/notes.ts';

export function computeStem(notePath: string): string | null {
	if (!notePath) return null;
	const filename = notePath.split('/').pop() ?? '';
	const stem = filename.replace(/\.md$/i, '');
	return stem === '' ? null : stem;
}

export function validateName(name: string): string | null {
	if (!name) return 'Name must not be empty';
	if (/[\\/:*?"<>|]/.test(name)) return 'Name contains invalid characters';
	if (name === '.' || name === '..') return 'Invalid name';
	return null;
}

/** What to know before a note gets this name, or null. */
export function warningFor(name: string): string | null {
	return /[#^[\]]/.test(name)
		? 'No link can lead to a name with #, ^, [ or ], so links to this note will not be updated. Press Enter again to rename it.'
		: null;
}

export function hasFrontmatterTitle(frontmatter: Record<string, unknown> | null | undefined): boolean {
	return (
		typeof frontmatter?.title === 'string' && (frontmatter.title as string).trim() !== ''
	);
}

/** Renames a note by its title, once nothing is left to save under its old path. */
export function renameNoteWhenSaved(
	vault: string,
	path: string,
	name: string,
	open: (response: RenameNoteResponse) => void,
	{
		rename = renameNote,
		hasUnsaved = (vault: string, isAsked: (path: string) => boolean) =>
			noteTexts.hasUnsaved(vault, isAsked)
	} = {}
) {
	return renameWhenSaved({
		isMoved: (candidate) => candidate === path,
		hasUnsaved: (isMoved) => hasUnsaved(vault, isMoved),
		rename: () => rename(vault, path, name),
		open
	});
}

/** What to say after a note or a folder was renamed if links in some notes may lead elsewhere now. */
export function oldLinksNotice(
	response: Pick<LinksAnswer, 'notes_not_updated' | 'links_error'>,
	what = 'note'
): string | null {
	if (response.links_error) {
		return `The ${what} has its new name, but links to the old name were not updated: ${response.links_error}`;
	}
	const paths = response.notes_not_updated;
	if (!paths?.length) return null;
	const named = paths.slice(0, 3).join(', ');
	const more = paths.length > 3 ? ` and ${paths.length - 3} more` : '';
	const folders = paths.filter((path) => path.endsWith('/')).length;
	const notes = paths.length - folders;
	const who = [
		notes ? `${notes} ${notes === 1 ? 'note' : 'notes'}` : '',
		folders ? `the notes in ${folders} ${folders === 1 ? 'folder' : 'folders'}` : ''
	]
		.filter(Boolean)
		.join(' and ');
	return `${who.charAt(0).toUpperCase()}${who.slice(1)} may have links that lead elsewhere now: ${named}${more}`;
}
