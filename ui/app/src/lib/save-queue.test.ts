import { describe, expect, it } from 'vitest';

import { ApiError } from './api/core.ts';
import type { NoteDetail } from './api/notes.ts';
import { keptTexts } from './kept-texts.ts';
import * as offlineQueue from './offline-queue.ts';
import { SaveQueue } from './save-queue.ts';

describe('a save that is sent later', () => {
	function setup() {
		const timers: (() => void | Promise<void>)[] = [];
		const answers: (string | number)[] = [];
		const told: string[] = [];
		const queue = new SaveQueue({
			autoInit: false,
			putNote: async (_vault, path) => {
				const answer = answers.shift();
				if (typeof answer !== 'string') throw new ApiError('refused', answer ?? 500);
				return { path, hash: answer };
			},
			getNote: async () => ({ hash: 'server', body: 'theirs' }) as NoteDetail,
			schedule: (callback) => timers.push(callback),
			cancel: (handle) => {
				timers[(handle as number) - 1] = () => {};
			}
		});
		const save = (text: string) =>
			queue.save('v', 'a.md', text, {
				expectedHash: 'old',
				later: {
					onSending: () => told.push(`${text} sending`),
					onSent: (hash) => told.push(`${text} sent ${hash}`),
					onError: () => told.push(`${text} failed`),
					onGivenUp: () => told.push(`${text} given up`)
				}
			});
		const retry = () => timers.at(-1)?.();
		return { queue, answers, told, save, retry };
	}

	it('tells the hash once the save is through', async () => {
		const { answers, told, save, retry } = setup();
		answers.push(500, 500, 'new');
		expect((await save('one')).hash).toBe('old');
		expect(told).toEqual([]);
		await retry();
		await retry();
		expect(told).toEqual(['one sending', 'one failed', 'one sending', 'one sent new']);
	});

	it('tells it also when the connection is back', async () => {
		const { queue, answers, told, save } = setup();
		answers.push(500, 500, 'new');
		await save('one');
		await save('two');
		await queue.flushOnReconnect();
		expect(told).toEqual(['two sending', 'two sent new']);
	});

	it('tells when it does not try any more', async () => {
		const { answers, told, save, retry } = setup();
		answers.push(500, 500, 500, 500);
		expect((await save('one')).queued).toBe(true);
		for (let tries = 0; tries < 3; tries += 1) await retry();
		expect(told.filter((line) => line === 'one given up')).toHaveLength(1);
		expect(told.at(-1)).toBe('one given up');

		answers.push(500, 422);
		await save('two');
		await retry();
		expect(told.at(-1)).toBe('two given up');
	});

	it('is not queued if nobody wants it by then', async () => {
		const { queue } = setup();
		const save = queue.save('v', 'left.md', 'old', { expectedHash: 'v0', isWanted: () => false });
		await expect(save).rejects.toThrow('refused');
		expect(await queue.hasQueued('v', (path) => path === 'left.md')).toBe(false);
	});

	it('sends nothing that was forgotten', async () => {
		const { queue, answers, told, save, retry } = setup();
		answers.push(500, 'new');
		await save('one');
		await queue.forget('v', 'a.md');
		await retry();
		await queue.flushOnReconnect();
		expect(told).toEqual([]);
	});
});

describe('what the queue sends', () => {
	/** A daemon with notes that answers a save as the real one does, unless `refuse` says else. */
	async function setup() {
		const notes: Record<string, { body: string; hash: string }> = {};
		for (const path of ['a.md', 'b.md', 'c.md']) notes[path] = { body: 'old', hash: 'v0' };
		const state = { refuse: (_path: string): number | null => 503 };
		const sent: string[] = [];
		const kept: string[] = [];
		const queue = new SaveQueue({
			autoInit: false,
			putNote: async (_vault, path, content, expectedHash) => {
				sent.push(`${path} ${expectedHash}`);
				const status = state.refuse(path);
				if (status) throw new ApiError('refused', status);
				if (expectedHash && expectedHash !== notes[path].hash) {
					throw new ApiError('conflict', 409);
				}
				notes[path] = { body: content, hash: `${notes[path].hash}+` };
				return { path, hash: notes[path].hash };
			},
			getNote: async (_vault, path) => notes[path] as NoteDetail,
			keepRefused: ({ path, content }, error) =>
				void kept.push(`${path} ${content} ${(error as ApiError).status}`),
			schedule: () => 0,
			cancel: () => {}
		});
		for (const { id } of await offlineQueue.getAll()) await offlineQueue.dequeue(id);
		const save = (path: string, text = 'mine') =>
			queue.save('v', path, text, { expectedHash: 'v0' });
		const waiting = async () => (await offlineQueue.getAll()).map(({ path }) => path);
		return { queue, notes, state, sent, kept, save, waiting };
	}

	it('does not replace a change made elsewhere', async () => {
		const { queue, notes, state, sent, kept, save, waiting } = await setup();
		await save('a.md');
		notes['a.md'] = { body: 'theirs', hash: 'v7' };
		state.refuse = () => null;
		await queue.flushOnReconnect();
		expect(sent).toEqual(['a.md v0', 'a.md v0']);
		expect(notes['a.md'].body).toBe('theirs');
		expect(kept).toEqual(['a.md mine 409']);
		expect(await waiting()).toEqual([]);
	});

	it.each([403, 404, 409, 422])('goes on with the next save after a %i', async (status) => {
		const { queue, notes, state, kept, save, waiting } = await setup();
		for (const path of ['a.md', 'b.md', 'c.md']) await save(path);
		state.refuse = (path) => (path === 'b.md' ? status : null);
		await queue.flushOnReconnect();
		expect(Object.values(notes).map(({ body }) => body)).toEqual(['mine', 'old', 'mine']);
		expect(kept).toEqual([`b.md mine ${status}`]);
		expect(await waiting()).toEqual([]);
	});

	it('keeps all saves while the daemon does not answer', async () => {
		const { queue, kept, save, waiting } = await setup();
		for (const path of ['a.md', 'b.md']) await save(path);
		await queue.flushOnReconnect();
		expect(kept).toEqual([]);
		expect(await waiting()).toEqual(['a.md', 'b.md']);
	});

	it('knows a text again whose answer was lost', async () => {
		const { queue, notes, state, kept, save, waiting } = await setup();
		await save('a.md');
		notes['a.md'] = { body: 'mine\n', hash: 'v1' };
		state.refuse = () => null;
		await queue.flushOnReconnect();
		expect(kept).toEqual([]);
		expect(await waiting()).toEqual([]);
		notes['b.md'] = { body: 'mine\n', hash: 'v1' };
		expect(await save('b.md')).toEqual({ path: 'b.md', hash: 'v1' });
	});

	it('does not send a save of an earlier version that does not say its version', async () => {
		const { queue, notes, state, sent, kept } = await setup();
		const old = { vault: 'v', timestamp: 0, retryCount: 0 };
		await offlineQueue.enqueue({ ...old, path: 'a.md', content: 'mine' });
		await offlineQueue.enqueue({ ...old, path: 'b.md', content: 'old' });
		state.refuse = () => null;
		await queue.flushOnReconnect();
		expect(sent).toEqual([]);
		expect(kept).toEqual(['a.md mine 409']);
		expect(notes['a.md'].body).toBe('old');
	});

	it('gives the text of a page that is gone to the user, once', async () => {
		for (const { id } of await offlineQueue.getAll()) await offlineQueue.dequeue(id);
		const queue = new SaveQueue({
			autoInit: false,
			putNote: async () => {
				throw new ApiError('a.md is read-only', 403);
			},
			getNote: async () => ({ hash: 'v0', body: 'old' }) as NoteDetail
		});
		const save = { vault: 'v', timestamp: 0, retryCount: 0, expectedHash: 'v0' };
		await offlineQueue.enqueue({ ...save, path: 'a.md', content: 'mine' });
		await offlineQueue.enqueue({ ...save, path: 'b.md', content: 'mine too' });
		// The page that is gone wrote this one down as well.
		keptTexts.put({ id: 'known', vault: 'v', path: 'b.md', text: 'mine too', hash: 'v0' });
		await queue.flushOnReconnect();
		const kept = keptTexts.all().map(({ path, text, hash, failed }) => [path, text, hash, failed]);
		const failed = { kind: 'other', message: 'a.md is read-only' };
		expect(kept.sort()).toEqual([
			['a.md', 'mine', 'v0', failed],
			['b.md', 'mine too', 'v0', failed]
		]);
	});
});
