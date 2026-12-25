import { describe, expect, it } from 'vitest';

import { ApiError } from './api/core.ts';
import type { NoteDetail } from './api/notes.ts';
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
			getNote: async () => ({ hash: 'server' }) as NoteDetail,
			listNotes: async () => [],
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
					onError: () => told.push(`${text} failed`)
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
});
