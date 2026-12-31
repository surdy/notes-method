import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { get } from 'svelte/store';

import { capture } from './capture.ts';
import {
	accessRefusal,
	apiFetch,
	isNetworkError,
	isNoAnswer,
	NO_ANSWER,
	reasonOr,
	resolveApiBase,
	vaultLoading,
	versionMismatch
} from './core.ts';
import { commitCheckpoint } from './git.ts';
import {
	createNote,
	ensureDaily,
	getNote,
	listNotes,
	putNote,
	renameFolder,
	renameNote,
	toggleTaskStatus
} from './notes.ts';
import { routeApply } from './routing.ts';
import { executeSql } from './sql.ts';
import { instantiateTemplate } from './templates.ts';
import { appendMessage, createThread } from './transcripts.ts';
import { addVault, removeVault } from './vaults.ts';

afterEach(() => {
	versionMismatch.set(null);
	accessRefusal.set(null);
	vi.unstubAllGlobals();
	vi.useRealTimers();
});

describe('apiFetch', () => {
	it('retries transient network errors before succeeding', async () => {
		vi.useFakeTimers();
		const fetchMock = vi
			.fn<typeof fetch>()
			.mockRejectedValueOnce(new TypeError('Failed to fetch'))
			.mockRejectedValueOnce(new TypeError('Failed to fetch'))
			.mockResolvedValueOnce(new Response('ok', { status: 200 }));
		vi.stubGlobal('fetch', fetchMock);

		const responsePromise = apiFetch('/api/status');

		await vi.runOnlyPendingTimersAsync();
		await vi.runOnlyPendingTimersAsync();

		const response = await responsePromise;

		expect(response.status).toBe(200);
		expect(fetchMock).toHaveBeenCalledTimes(3);
	});

	it('does not retry successful fetch responses with error status codes', async () => {
		const fetchMock = vi.fn<typeof fetch>().mockResolvedValue(new Response('boom', { status: 500 }));
		vi.stubGlobal('fetch', fetchMock);

		const response = await apiFetch('/api/status');

		expect(response.status).toBe(500);
		expect(fetchMock).toHaveBeenCalledTimes(1);
	});
});

describe('a request whose answer is lost', () => {
	/** The daemon does what it is asked to do, and only nobody hears of it. */
	function lostAnswers() {
		const fetchMock = vi.fn<typeof fetch>().mockRejectedValue(new TypeError('Failed to fetch'));
		vi.stubGlobal('fetch', fetchMock);
		vi.useFakeTimers();
		return async (request: () => Promise<unknown>) => {
			fetchMock.mockClear();
			const cause = request().then(
				() => null,
				(error: unknown) => error
			);
			await vi.runAllTimersAsync();
			return { requests: fetchMock.mock.calls.length, cause: await cause };
		};
	}

	const changes: Record<string, () => Promise<unknown>> = {
		'quick capture': () => capture('v', 'text'),
		'a new note': () => createNote('v', 'A', ''),
		'a new name of a note': () => renameNote('v', 'A.md', 'B'),
		'a new name of a folder': () => renameFolder('v', 'F', 'G'),
		'a task': () => toggleTaskStatus('v', 'A.md', 'h', 'done'),
		'the daily note': () => ensureDaily('v'),
		'a note from a template': () => instantiateTemplate('v', 'T', {}),
		archiving: () => routeApply('v', ['A.md']),
		'a chat message': () => appendMessage('v', 't', 'user', 'text'),
		'a new chat': () => createThread('v', 'T'),
		'a commit': () => commitCheckpoint('v', 'm'),
		'a new vault': () => addVault('v', '/v'),
		'a removed vault': () => removeVault('v'),
		'a save without a version': () => putNote('v', 'A.md', 'text')
	};

	it.each(Object.entries(changes))('is not sent again: %s', async (_name, request) => {
		const { requests, cause } = await lostAnswers()(request);
		expect(requests).toBe(1);
		expect(isNoAnswer(cause)).toBe(true);
		expect(reasonOr('Failed.', cause)).toBe(NO_ANSWER);
	});

	it.each([
		['a note', () => getNote('v', 'A.md')],
		['a query', () => executeSql('v', 'SELECT 1')],
		['a save with its version', () => putNote('v', 'A.md', 'text', 'v0')]
	])('is sent again if that changes nothing: %s', async (_name, request) => {
		const { requests, cause } = await lostAnswers()(request);
		expect(requests).toBe(4);
		expect(reasonOr('Failed.', cause)).toBe('Failed.');
	});
});

describe('a note that cannot be filed', () => {
	it('says why', async () => {
		const reason = 'the properties of the note cannot be read, so A.md was not filed';
		const refused = async () => Response.json({ error: reason }, { status: 422 });
		vi.stubGlobal('fetch', vi.fn(refused));
		const cause = await routeApply('v', ['A.md']).catch((error: unknown) => error);
		expect(reasonOr('Failed.', cause)).toBe(reason);
	});
});

describe('a vault that is still being loaded', () => {
	const loading = () =>
		Response.json(
			{ error: 'vault_loading', message: 'It is still being loaded.' },
			{ status: 503, headers: { 'Retry-After': '2' } }
		);
	/** The requests, whose first `count` answers come while the vault is loaded. */
	function load(count: number) {
		const bodies: unknown[] = [];
		const answer: typeof fetch = async (_input, init) => {
			bodies.push(init?.body);
			return bodies.length > count ? Response.json({ hash: 'v1' }) : loading();
		};
		vi.stubGlobal('fetch', vi.fn(answer));
		return bodies;
	}

	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	it.each([
		['a list', () => listNotes('v')],
		['a new note', () => createNote('v', 'A', 'text')],
		['a save without a version', () => putNote('v', 'A.md', 'text')]
	])('is waited for: %s', async (_name, request) => {
		const bodies = load(10);
		const answer = request();
		await vi.advanceTimersByTimeAsync(19_999);
		expect(bodies).toHaveLength(10);
		expect(get(vaultLoading)).toBe('It is still being loaded.');
		await vi.advanceTimersByTimeAsync(1);
		expect(await answer).toEqual({ hash: 'v1' });
		expect(bodies).toHaveLength(11);
		expect(new Set(bodies).size).toBe(1);
		expect(get(vaultLoading)).toBeNull();
	});

	it('is named until the last request has its answer', async () => {
		load(3);
		const answers = [listNotes('v'), listNotes('v')];
		await vi.advanceTimersByTimeAsync(2000);
		await Promise.race(answers);
		expect(get(vaultLoading)).not.toBeNull();
		await vi.advanceTimersByTimeAsync(2000);
		await Promise.all(answers);
		expect(get(vaultLoading)).toBeNull();
	});

	it('gives the answer of the daemon to a caller that stops waiting', async () => {
		const bodies = load(Infinity);
		const stop = new AbortController();
		const answer = apiFetch('/api/v/v/notes/A.md', { method: 'PUT', signal: stop.signal });
		await vi.advanceTimersByTimeAsync(3000);
		stop.abort();
		const response = await answer;
		expect(response.status).toBe(503);
		expect((await response.json()).error).toBe('vault_loading');
		expect(bodies).toHaveLength(2);
		expect(get(vaultLoading)).toBeNull();
	});

	it('is not waited for if it does not open', async () => {
		const answer = () => Response.json({ error: 'vault_unavailable' }, { status: 503 });
		const asked = vi.fn<typeof fetch>().mockImplementation(async () => answer());
		vi.stubGlobal('fetch', asked);
		const response = await apiFetch('/api/v/v/notes');
		expect((await response.json()).error).toBe('vault_unavailable');
		expect(asked).toHaveBeenCalledTimes(1);
	});
});

describe('access refusals', () => {
	const refuse = (code: string) =>
		Response.json({ error: code, message: `change the setting for ${code}` }, { status: 403 });
	const answer = async (response: Response, method = 'GET') => {
		vi.stubGlobal('fetch', vi.fn<typeof fetch>().mockResolvedValue(response));
		return apiFetch('/api/status', { method });
	};

	it('keeps the message until the daemon answers, and leaves the body readable', async () => {
		const response = await answer(refuse('host_not_allowed'));
		expect(get(accessRefusal)?.message).toBe('change the setting for host_not_allowed');
		expect((await response.json()).error).toBe('host_not_allowed');

		await answer(new Response('', { status: 500 }));
		expect(get(accessRefusal)).not.toBeNull();
		await answer(new Response('ok'));
		expect(get(accessRefusal)).toBeNull();
	});

	it('does not take a read for the end of refused writes', async () => {
		await answer(refuse('origin_not_allowed'), 'PUT');
		await answer(new Response('ok'));
		expect(get(accessRefusal)).not.toBeNull();
		await answer(new Response('ok'), 'POST');
		expect(get(accessRefusal)).toBeNull();
	});

	it('ignores other answers with status 403', async () => {
		await answer(refuse('something_else'));
		await answer(new Response('<html>', { status: 403 }));
		expect(get(accessRefusal)).toBeNull();
	});
});

describe('isNetworkError', () => {
	it('detects fetch type errors', () => {
		expect(isNetworkError(new TypeError('Failed to fetch'))).toBe(true);
		expect(isNetworkError(new Error('Failed to fetch'))).toBe(false);
	});
});

describe('resolveApiBase', () => {
	it('uses apiBase from the embedded desktop app URL', () => {
		const url = new URL(
			'notesmith-app://localhost/app/?apiBase=http%3A%2F%2F100.64.0.10%3A27183&vault=work'
		);

		expect(resolveApiBase(url)).toBe('http://100.64.0.10:27183');
	});

	it('is ignored by the app that a daemon serves', () => {
		const query = 'app/?apiBase=http%3A%2F%2Fother.example%3A27183';
		for (const base of ['http://127.0.0.1:27183/', 'https://notes.example.com/']) {
			expect(resolveApiBase(new URL(query, base), false)).toBe('');
		}
		expect(resolveApiBase(new URL(query, 'http://notesmith-app.localhost/'), false)).toBe(
			'http://other.example:27183'
		);
		expect(resolveApiBase(new URL(query, 'http://localhost:5173/'), true)).toBe(
			'http://other.example:27183'
		);
	});

	it('ignores missing or unsafe apiBase values', () => {
		expect(resolveApiBase(new URL('notesmith-app://localhost/app/'))).toBe('');
		expect(resolveApiBase(new URL('notesmith-app://localhost/app/?apiBase=javascript:alert(1)'))).toBe(
			''
		);
	});
});
