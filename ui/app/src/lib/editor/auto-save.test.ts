import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { createAutoSave } from './auto-save.ts';

describe('createAutoSave', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	function setup() {
		const calls: { content: string; resolve: () => void; reject: () => void }[] = [];
		const autoSave = createAutoSave({
			save: (content) =>
				new Promise((resolve, reject) => {
					calls.push({
						content,
						resolve: () => resolve({ hash: content }),
						reject: () => reject(new Error('refused'))
					});
				})
		});
		return { autoSave, calls };
	}

	it('waits in flush for a save that runs already', async () => {
		const { autoSave, calls } = setup();
		autoSave.schedule('one');
		await vi.advanceTimersByTimeAsync(1000);
		let flushed = false;
		const flush = autoSave.flush('two').then(() => (flushed = true));
		await vi.advanceTimersByTimeAsync(0);
		expect(flushed).toBe(false);
		calls[0].resolve();
		await vi.advanceTimersByTimeAsync(0);
		expect(calls.map((call) => call.content)).toEqual(['one', 'two']);
		expect(flushed).toBe(false);
		calls[1].resolve();
		await flush;
	});

	it('fails in flush when the text cannot be saved', async () => {
		const { autoSave, calls } = setup();
		autoSave.schedule('one');
		await vi.advanceTimersByTimeAsync(1000);
		const flush = expect(autoSave.flush()).rejects.toThrow('refused');
		calls[0].reject();
		await vi.advanceTimersByTimeAsync(0);
		calls[1].reject();
		await flush;
	});

	it('does not try the same text again on its own', async () => {
		const { autoSave, calls } = setup();
		autoSave.schedule('one');
		await vi.advanceTimersByTimeAsync(1000);
		calls[0].reject();
		await vi.advanceTimersByTimeAsync(5000);
		expect(calls).toHaveLength(1);
	});

	it('forgets a failed text that was cancelled meanwhile', async () => {
		const { autoSave, calls } = setup();
		autoSave.schedule('of the last note');
		await vi.advanceTimersByTimeAsync(1000);
		autoSave.cancel();
		calls[0].reject();
		await vi.advanceTimersByTimeAsync(0);
		await autoSave.flush();
		expect(calls).toHaveLength(1);
	});
});
