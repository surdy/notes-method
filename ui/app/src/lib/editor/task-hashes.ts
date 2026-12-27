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

/**
 * Those of the hashes that stand for one of the `lines` of the editor only. The daemon refuses the
 * others, but only as long as the equal lines are there: if one of them changes on disk, it would
 * take the other. All lines count, also in frontmatter, code and comments, as for the daemon, and
 * without white space at the end, which saving takes away.
 */
export function uniqueTaskHashes(
	hashes: Map<string, string>,
	lines: Iterable<string>
): Map<string, string> {
	if (hashes.size === 0) return hashes;
	const seen = new Set<string>();
	const repeated = new Set<string>();
	for (const line of lines) {
		const saved = line.trimEnd();
		if (seen.has(saved)) repeated.add(saved);
		seen.add(saved);
	}
	return new Map([...hashes].filter(([line]) => !repeated.has(line.trimEnd())));
}
