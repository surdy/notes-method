import { API_BASE, ApiError, readErrorBody, refusal, apiFetch, encodePath } from './core.ts';

export interface NoteSummary {
	path: string;
	title: string;
	tags: string[];
	created_at?: string;
	updated_at?: string;
	mtime_unix?: number;
	frontmatter?: Record<string, unknown> | null;
}

export interface NoteDetail {
	path: string;
	body: string;
	frontmatter: Record<string, unknown> | null;
	raw_frontmatter?: string | null;
	tasks?: NoteTask[];
	hash: string;
}

export interface WriteNoteResponse {
	path: string;
	hash: string;
}

export interface RenameFolderResponse {
	from: string;
	to: string;
	folder_note_from: string | null;
	folder_note_to: string | null;
}

export interface RenameNoteResponse {
	from: string;
	to: string;
	references_rewritten: number;
	/** Notes that may still link to the old name, and folders, which end in `/`. Older daemons do not say. */
	notes_not_updated?: string[];
	/** Why no links were updated at all. Older daemons do not say. */
	links_error?: string | null;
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

export async function getNoteHtmlInline(vault: string, path: string): Promise<string> {
	const res = await apiFetch(
		`${API_BASE}/api/v/${encodeURIComponent(vault)}/html/${encodePath(path)}?inline_styles=true`
	);
	if (!res.ok) throw new Error(`Failed to render note HTML: ${res.status}`);
	return res.text();
}

export async function searchNotes(vault: string, query: string): Promise<NoteSummary[]> {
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
