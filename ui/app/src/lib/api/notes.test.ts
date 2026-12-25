import { afterEach, describe, expect, it, vi } from 'vitest';

import { ApiError, reasonOr } from './core.ts';
import { createNote, renameFolder, renameNote } from './notes.ts';

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('a refused change of a note or folder', () => {
	const changes = [
		['create note', () => createNote('work', 'A', '')],
		['rename folder', () => renameFolder('work', 'F', 'G')],
		['rename note', () => renameNote('work', 'A.md', 'B')]
	] as const;

	it.each(changes)('says why: %s', async (what, change) => {
		const answer = vi.fn<typeof fetch>();
		vi.stubGlobal('fetch', answer);
		const reason = 'note already exists: A.md';
		answer.mockResolvedValueOnce(new Response(JSON.stringify({ error: reason }), { status: 409 }));
		await expect(change()).rejects.toMatchObject({ message: reason, status: 409 });
		answer.mockResolvedValueOnce(new Response('<html>', { status: 502 }));
		await expect(change()).rejects.toThrow(`Failed to ${what}: 502`);
	});

	it('is told in general words if there was no answer', () => {
		expect(reasonOr('Failed.', new ApiError('taken', 409))).toBe('taken');
		expect(reasonOr('Failed.', new TypeError('failed to fetch'))).toBe('Failed.');
	});
});
