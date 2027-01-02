import { API_BASE, ApiError, readErrorBody, refusal, apiFetch, encodePath } from './core.ts';

export interface NoteSummary {
	path: string;
	title: string;
	tags: string[];
	created_at?: string;
	updated_at?: string;
	mtime_unix?: number;
	frontmatter?: Record<string, unknown> | null;
	/** Files such as `a.png` if this is `a.png.md` or has that title: a link with this name leads to them first. Mostly left out. */
	other_files?: string[];
}

export interface NoteDetail {
	path: string;
	body: string;
	frontmatter: Record<string, unknown> | null;
	raw_frontmatter?: string | null;
	/** The file up to the start of `body`, byte for byte. Older daemons do not say. */
	before_body?: string;
	tasks?: NoteTask[];
	hash: string;
}

export interface WriteNoteResponse {
	path: string;
	hash: string;
}

/** What became of the links to what has another name now. */
export interface LinksAnswer {
	/** Older daemons do not say it for folders. */
	references_rewritten?: number;
	/** Notes that may have links which lead elsewhere now, and folders, which end in `/`. Older daemons do not say. */
	notes_not_updated?: string[];
	/** Why no links were updated at all. Older daemons do not say. */
	links_error?: string | null;
}

export interface RenameFolderResponse extends LinksAnswer {
	from: string;
	to: string;
	folder_note_from: string | null;
	folder_note_to: string | null;
}

export interface RenameNoteResponse extends LinksAnswer {
	from: string;
	to: string;
}

export type TaskMutationStatus =
	| 'todo'
	| 'in_progress'
	| 'blocked'
	| 'waiting'
	| 'on_hold'
	| 'done'
	| 'cancelled';

export interface SourcePosition {
	line: number;
	column: number;
	offset: number;
	length: number;
}

export interface NoteTask {
	status_char: string;
	status_group: 'open' | 'done';
	content: string;
	position: SourcePosition;
	content_hash?: string | null;
}

export async function listNotes(vault: string): Promise<NoteSummary[]> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/notes`);
	if (!res.ok) {
		const { code, message } = await readErrorBody(res);
		throw new ApiError(message ?? `Failed to list notes: ${res.status}`, res.status, code);
	}
	return res.json();
}

/** How long a save may take. It can have arrived even so, which the queue finds out. */
export const SAVE_LIMIT_MS = 30_000;

/** `limitMs`: how long to wait for the whole answer. */
export async function getNote(vault: string, path: string, limitMs?: number): Promise<NoteDetail> {
	const res = await apiFetch(
		`${API_BASE}/api/v/${encodeURIComponent(vault)}/notes/${encodePath(path)}`,
		limitMs === undefined ? undefined : { signal: AbortSignal.timeout(limitMs) }
	);
	if (!res.ok) {
		const { code, message } = await readErrorBody(res);
		throw new ApiError(message ?? `Failed to get note: ${res.status}`, res.status, code);
	}
	return res.json();
}

/** `taskKey` begins each mark on a checkbox that is a task. A note cannot know it. */
export async function getNoteHtml(
	vault: string,
	path: string
): Promise<{ html: string; taskKey: string }> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/html/${encodePath(path)}`);
	if (!res.ok) throw new Error(`Failed to render note: ${res.status}`);
	return { html: await res.text(), taskKey: res.headers.get('X-Notesmith-Task-Key') ?? '' };
}

/** So often a page is asked for again if the daemon has too many to make. */
const PAGE_TRIES = 4;
/** As the daemon says, but nobody waits longer for one of them. */
const MOST_PAUSE_MS = 5_000;

/** Where a search has found its text in a note: how many bytes of the file are there from its start on. */
export interface SearchHit {
	rest: number;
	text: string;
}

/** Where a reader wants to be: what a link has after its first `#`, or the place of a search result. */
export type NotePlace = string | SearchHit;

/** The answer with the page of a note, which `readPage` reads. With `at` the page says where that is. An older daemon does not. */
export async function getNotePage(vault: string, path: string, signal?: AbortSignal, at: NotePlace | null = null): Promise<Response> {
	const params = new URLSearchParams();
	if (typeof at === 'string') {
		params.set('at', at);
	} else if (at) {
		params.set('hit_rest', String(at.rest));
		params.set('hit_text', at.text);
	}
	const query = params.size > 0 ? `?${params}` : '';
	for (let tries = 1; ; tries += 1) {
		const res = await apiFetch(
			`${API_BASE}/api/v/${encodeURIComponent(vault)}/page/${encodePath(path)}${query}`,
			{ signal }
		);
		if (res.ok) return res;
		const error = await refusal(res, 'Failed to load note');
		if (error.code !== 'too_many_pages' || tries === PAGE_TRIES) throw error;
		const seconds = Number(res.headers.get('Retry-After')) || 1;
		await pause(Math.min(seconds * 1000, MOST_PAUSE_MS), signal);
	}
}

/**
 * How many lines a note has below the one where a place starts, and the hash of what was counted. `column` is that of a search result in
 * its line, or null if it can be another one. Null if there is no such place.
 */
export async function getLinesBelow(
	vault: string,
	path: string,
	at: NotePlace
): Promise<{ lines: number; column: number | null; hash: string } | null> {
	const { lines_below: lines, hash, hit } = await (await getNotePage(vault, path, undefined, at)).json();
	return Number.isSafeInteger(lines) && lines >= 0 ? { lines, column: hit?.column ?? null, hash } : null;
}

function pause(ms: number, signal?: AbortSignal): Promise<void> {
	return new Promise((done, fail) => {
		const stop = () => {
			clearTimeout(timer);
			fail(signal?.reason);
		};
		const timer = setTimeout(() => {
			signal?.removeEventListener('abort', stop);
			done();
		}, ms);
		if (signal?.aborted) stop();
		else signal?.addEventListener('abort', stop, { once: true });
	});
}

/** A note for other programs. Both are of the same text of its file. */
export interface NoteCopy {
	/** A whole document. */
	html: string;
	/** Without the properties. */
	markdown: string;
}

export async function getNoteCopy(vault: string, path: string): Promise<NoteCopy> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/copy/${encodePath(path)}`);
	if (!res.ok) throw await refusal(res, 'Failed to render note HTML');
	return res.json();
}

export interface SearchResult {
	path: string;
	title: string;
	/** With `<b>` around what was found. */
	snippet?: string;
	/** Not if only the title has it. Older daemons do not say. */
	hit?: SearchHit;
}

export async function searchNotes(vault: string, query: string): Promise<SearchResult[]> {
	const res = await apiFetch(
		`${API_BASE}/api/v/${encodeURIComponent(vault)}/search?q=${encodeURIComponent(query)}`
	);
	if (!res.ok) throw new Error(`Search failed: ${res.status}`);
	return res.json();
}

export async function createNote(
	vault: string,
	title: string,
	content: string,
	folder?: string
): Promise<WriteNoteResponse> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/notes`, {
		method: 'POST',
		headers: { 'Content-Type': 'application/json' },
		body: JSON.stringify({ title, content, folder })
	});
	if (!res.ok) throw await refusal(res, 'Failed to create note');
	return res.json();
}

export async function renameFolder(
	vault: string,
	folderPath: string,
	name: string
): Promise<RenameFolderResponse> {
	const res = await apiFetch(
		`${API_BASE}/api/v/${encodeURIComponent(vault)}/folders-rename/${encodePath(folderPath)}`,
		{
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ name })
		}
	);
	if (!res.ok) throw await refusal(res, 'Failed to rename folder');
	return res.json();
}

export async function renameNote(
	vault: string,
	notePath: string,
	name: string
): Promise<RenameNoteResponse> {
	const res = await apiFetch(
		`${API_BASE}/api/v/${encodeURIComponent(vault)}/notes-rename/${encodePath(notePath)}`,
		{
			method: 'POST',
			headers: { 'Content-Type': 'application/json' },
			body: JSON.stringify({ name })
		}
	);
	if (!res.ok) throw await refusal(res, 'Failed to rename note');
	return res.json();
}

/** Browsers refuse more than 64 KiB for all requests together that outlive their page. */
const MAX_KEEPALIVE_BYTES = 60 * 1024;

export async function putNote(
	vault: string,
	path: string,
	content: string,
	expectedHash?: string | null,
	keepalive = false
): Promise<WriteNoteResponse> {
	const body = JSON.stringify({ content, expected_hash: expectedHash ?? undefined });
	const res = await apiFetch(
		`${API_BASE}/api/v/${encodeURIComponent(vault)}/notes/${encodePath(path)}`,
		{
			method: 'PUT',
			headers: { 'Content-Type': 'application/json' },
			body,
			signal: AbortSignal.timeout(SAVE_LIMIT_MS),
			keepalive: keepalive && new Blob([body]).size <= MAX_KEEPALIVE_BYTES
		},
		// With its version it replaces only the text that the first one would have replaced.
		{ repeat: Boolean(expectedHash) }
	);
	if (!res.ok) throw await refusal(res, 'Failed to save note');
	return res.json();
}

export async function toggleTaskStatus(
	vault: string,
	notePath: string,
	taskHash: string,
	status: TaskMutationStatus
): Promise<WriteNoteResponse> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/tasks/toggle`, {
		method: 'POST',
		headers: { 'Content-Type': 'application/json' },
		body: JSON.stringify({
			note_path: notePath,
			task_hash: taskHash,
			status
		})
	});
	if (!res.ok) throw await refusal(res, 'Failed to toggle task');
	return res.json();
}

/** A task as the page of a note names it, which has to be of the same state of the file. */
export interface PlacedTask {
	mark: number;
	hash: string;
	alike: number;
	note_hash: string;
}

export async function togglePlacedTask(
	vault: string,
	notePath: string,
	{ mark, hash, alike, note_hash }: PlacedTask,
	status: 'todo' | 'done'
): Promise<WriteNoteResponse> {
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/tasks/toggle`, {
		method: 'POST',
		headers: { 'Content-Type': 'application/json' },
		body: JSON.stringify({ note_path: notePath, task: { mark, hash, alike, note_hash }, status })
	});
	if (!res.ok) throw await refusal(res, 'Failed to toggle task');
	return res.json();
}

export async function ensureDaily(
	vault: string,
	date?: string
): Promise<{ path: string; created: boolean }> {
	const day = date ?? new Date().toISOString().slice(0, 10);
	const res = await apiFetch(`${API_BASE}/api/v/${encodeURIComponent(vault)}/daily/${day}`, {
		method: 'POST'
	});
	if (!res.ok) throw new Error(`Failed to ensure daily: ${res.status}`);
	return res.json();
}
