import { afterEach, describe, expect, it, vi } from 'vitest';

import { ApiError, reasonOr } from './core.ts';
import { createNote, putNote, renameFolder, renameNote, toggleTaskStatus } from './notes.ts';

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('a refused change of a note or folder', () => {
	const changes = [
		['create note', () => createNote('work', 'A', '')],
		['rename folder', () => renameFolder('work', 'F', 'G')],
		['rename note', () => renameNote('work', 'A.md', 'B')],
		['save note', () => putNote('work', 'A.md', '')],
		['toggle task', () => toggleTaskStatus('work', 'A.md', 'h', 'done')]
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

	it.each([
		[{ error: '' }, 'Failed to create note: 404', undefined],
		[{ error: ' ', message: '' }, 'Failed to create note: 404', undefined],
		[{ error: 'vault_not_found' }, 'Failed to create note: 404', 'vault_not_found'],
		[{ error: 'conflict' }, 'Failed to create note: 404', 'conflict'],
		[{ error: 'vault_not_found', message: '' }, 'Failed to create note: 404', 'vault_not_found'],
		[{ error: 'vault_not_found', message: 'No vault "work"' }, 'No vault "work"', 'vault_not_found'],
		[{ error: 'vault not found: work' }, 'vault not found: work', 'vault not found: work']
	])('shows no empty text and no bare code: %j', async (body, message, code) => {
		const answer = new Response(JSON.stringify(body), { status: 404 });
		vi.stubGlobal('fetch', vi.fn<typeof fetch>().mockResolvedValue(answer));
		const error = await createNote('work', 'A', '').catch((cause: unknown) => cause);
		expect(error).toBeInstanceOf(ApiError);
		expect(error).toMatchObject({ message, code });
	});

	it('is told in general words if there was no answer', () => {
		expect(reasonOr('Failed.', new ApiError('taken', 409))).toBe('taken');
		expect(reasonOr('Failed.', new TypeError('failed to fetch'))).toBe('Failed.');
	});
});
