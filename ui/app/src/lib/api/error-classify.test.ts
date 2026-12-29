import { afterEach, describe, expect, it } from 'vitest';

import { accessRefusal, ApiError, versionMismatch } from './core.ts';
import { classifyError } from './error-classify.ts';

const SAFETY_HINT = 'Your markdown files are safe on disk.';

afterEach(() => {
	accessRefusal.set(null);
	versionMismatch.set(null);
});

describe('classifyError', () => {
	it('classifies failed fetch errors as service-not-running', () => {
		const classified = classifyError(new TypeError('Failed to fetch'), 'list-notes');

		expect(classified.category).toBe('service-not-running');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('classifies connection reset errors as connection-lost', () => {
		const classified = classifyError(new TypeError('Network connection was lost'), 'note-detail');

		expect(classified.category).toBe('connection-lost');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it.each(['note_read_only', 'folder_read_only'])('gives the reason, also after a refused page: %s', (code) => {
		accessRefusal.set({ code: 'origin_not_allowed', message: 'not this page', onlyWrites: true });
		const error = new ApiError('nothing was saved: a.md is read-only', 403, code);
		const classified = classifyError(error, 'save-note');

		expect(classified).toMatchObject({ category: 'read-only', retryable: false });
		expect(classified.message).toContain('a.md is read-only');
		// Trying again does not help.
		expect(classified.action).toBeUndefined();
	});

	it('gives the reason for a note that may not be read', () => {
		accessRefusal.set({ code: 'origin_not_allowed', message: 'not this page', onlyWrites: true });
		const error = new ApiError('a.md may not be read', 403, 'note_not_readable');
		const classified = classifyError(error, 'note-detail');

		expect(classified).toMatchObject({ category: 'not-readable', retryable: false });
		expect(classified.message).toContain('a.md may not be read');
	});

	it('classifies known 404 responses as endpoint-not-found', () => {
		const classified = classifyError(new ApiError('Missing endpoint', 404), 'note-detail');

		expect(classified.category).toBe('endpoint-not-found');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('classifies conflict responses', () => {
		const classified = classifyError(new ApiError('Conflict', 409), 'save-note');

		expect(classified.category).toBe('conflict');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('classifies rate-limited responses', () => {
		const classified = classifyError(new ApiError('Slow down', 429), 'list-notes');

		expect(classified.category).toBe('rate-limited');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('classifies server errors', () => {
		const classified = classifyError(new ApiError('Boom', 500), 'save-note');

		expect(classified.category).toBe('server-error');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('says why a vault is not available', () => {
		const reason = 'The folder /x does not exist.';
		const error = new ApiError(reason, 503, 'vault_unavailable');
		const classified = classifyError(error, 'list-notes');

		expect(classified.category).toBe('vault-unavailable');
		expect(classified.message).toBe(reason);
	});

	it('does not blame the folder of a vault that is still being loaded', () => {
		const error = new ApiError('It opens soon.', 503, 'vault_loading');
		const classified = classifyError(error, 'list-notes');

		expect(classified).toMatchObject({
			category: 'vault-unavailable',
			title: 'Vault still loading',
			message: 'It opens soon.',
			hint: SAFETY_HINT,
			retryable: true
		});
	});

	it('falls back to unknown for unrecognized errors', () => {
		const classified = classifyError(new Error('Unexpected'), 'list-notes');

		expect(classified.category).toBe('unknown');
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('classifies vault-not-found 404 as a vault removal, not a version mismatch', () => {
		const classified = classifyError(
			new ApiError('vault not found: x', 404, 'vault_not_found'),
			'list-notes'
		);

		expect(classified.title).toBe('Vault no longer exists');
		expect(classified.retryable).toBe(false);
		expect(classified.hint).toBe(SAFETY_HINT);
	});

	it('recognizes the legacy "vault not found: <name>" code', () => {
		const classified = classifyError(
			new ApiError('not found', 404, 'vault not found: alpha'),
			'list-notes'
		);

		expect(classified.title).toBe('Vault no longer exists');
	});

	it('still treats 404 without a vault-not-found code as a version mismatch', () => {
		const classified = classifyError(new ApiError('Not found', 404), 'list-notes');

		expect(classified.title).toBe('Version mismatch detected');
	});

	it('says that a note is gone, and does not blame the version', () => {
		for (const hint of ['note-detail', 'save-note', 'toggle-task']) {
			const gone = new ApiError('Note not found: a.md', 404, 'Note not found: a.md');
			expect(classifyError(gone, hint)).toMatchObject({
				category: 'note-gone',
				action: { type: 'retry' }
			});
			const unknown = classifyError(new ApiError('Failed: 404', 404), hint);
			expect(unknown.category).toBe('endpoint-not-found');
		}
	});
});
