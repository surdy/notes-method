import type { NoteDetail } from '$lib/api';
import type { TaskGroup } from '../task-box';

/** What the vault says about the statuses that are in the note, by their character. */
export function buildTaskGroups(note: Pick<NoteDetail, 'tasks'>): Map<string, TaskGroup> {
	return new Map((note.tasks ?? []).map((task) => [task.status_char, task.status_group]));
}

/**
 * The hash of the daemon for each line of the note that it takes for a task. Which lines look like
 * one here does not matter: only the daemon knows, and it says in which line each task is.
 */
export function buildTaskHashes(note: Pick<NoteDetail, 'body' | 'tasks'>): Map<string, string> {
	const hashes = new Map<string, string>();
	// Without the mark at the start of a file, which the editor does not show.
	const lines = note.body.replace(/^\uFEFF+/, '').split(/\r?\n/);
	for (const { position, content_hash } of note.tasks ?? []) {
		const line = lines[position.line - 1];
		// The editor also ends a line at a CR alone, and the daemon does not. So this is no line there.
		if (line !== undefined && content_hash && !line.includes('\r')) hashes.set(line, content_hash);
	}
	return hashes;
}

/** A line without what an older daemon takes away at its end when it saves. Not `trimEnd`, which takes more, such as a no-break space. */
function saved(line: string): string {
	let end = line.length;
	while (end > 0 && ' \t\r'.includes(line[end - 1])) end--;
	return line.slice(0, end);
}

/**
 * Those of the hashes that stand for one of the `lines` of the editor only. The daemon refuses the
 * others, but only as long as the equal lines are there: if one of them changes on disk, it would
 * take the other. All lines count, also in frontmatter, code and comments, as for the daemon, and
 * without white space at the end, which an older one takes away when it saves.
 */
export function uniqueTaskHashes(
	hashes: Map<string, string>,
	lines: Iterable<string>
): Map<string, string> {
	if (hashes.size === 0) return hashes;
	const seen = new Set<string>();
	const repeated = new Set<string>();
	for (const line of lines) {
		const text = saved(line);
		if (seen.has(text)) repeated.add(text);
		seen.add(text);
	}
	return new Map([...hashes].filter(([line]) => !repeated.has(saved(line))));
}
