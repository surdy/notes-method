import type { NoteDetail } from '$lib/api';

/**
 * The hash of the daemon for each line of the note that it takes for a task. Which lines look like
 * one here does not matter: only the daemon knows, and it says in which line each task is.
 */
export function buildTaskHashes(note: Pick<NoteDetail, 'body' | 'tasks'>): Map<string, string> {
	const hashes = new Map<string, string>();
	// The editor also ends a line there, and the daemon does not. So the lines would not match.
	if (/\r(?!\n)/.test(note.body)) return hashes;
	const lines = note.body.split(/\r?\n/);
	for (const { position, content_hash } of note.tasks ?? []) {
		const line = lines[position.line - 1];
		if (line !== undefined && content_hash) hashes.set(line, content_hash);
	}
	return hashes;
}
