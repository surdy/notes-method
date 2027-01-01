import { afterEach, describe, expect, it, vi } from 'vitest';

import {
	isSavedNow,
	NotSavedError,
	registerOpenEditor,
	renameWhenSaved,
	SAVED_WITHIN_MS
} from './open-editor.ts';

describe('renameWhenSaved', () => {
	let unregister = () => {};
	afterEach(() => unregister());

	function setup({
		save = async () => {},
		open = () => {},
		queued = false,
		path = 'a/n.md'
	} = {}) {
		const steps: string[] = [];
		unregister = registerOpenEditor({
			path: () => path,
			save: async () => {
				steps.push('save');
				await save();
			},
			moving: (isMoved) => {
				if (!isMoved(path)) return () => {};
				steps.push('lock');
				return () => void steps.push('unlock');
			}
		});
		const run = () =>
			renameWhenSaved({
				isMoved: (candidate) => candidate.startsWith('a/'),
				hasUnsaved: async () => queued,
				rename: async () => {
					steps.push('rename');
					return 'done';
				},
				open: (result) => {
					open();
					steps.push(`open ${result}`);
				}
			});
		return { steps, run };
	}

	it('saves the open note first, and nobody types meanwhile', async () => {
		const { steps, run } = setup();
		await expect(run()).resolves.toBe('done');
		expect(steps).toEqual(['lock', 'save', 'rename', 'open done', 'unlock']);
	});

	it('does not rename when the open note could not be saved', async () => {
		const { steps, run } = setup({
			save: async () => {
				throw new Error('conflict');
			}
		});
		await expect(run()).rejects.toBeInstanceOf(NotSavedError);
		expect(steps).toEqual(['lock', 'save', 'unlock']);
	});

	it('does not wait for ever for a save that gets no answer', async () => {
		vi.useFakeTimers();
		const { steps, run } = setup({ save: () => new Promise(() => {}) });
		const refused = expect(run()).rejects.toBeInstanceOf(NotSavedError);
		await vi.advanceTimersByTimeAsync(SAVED_WITHIN_MS);
		await refused;
		expect(steps).toEqual(['lock', 'save', 'unlock']);
		vi.useRealTimers();
	});

	it('does not rename while a save waits for the daemon', async () => {
		const { steps, run } = setup({ queued: true });
		await expect(run()).rejects.toBeInstanceOf(NotSavedError);
		expect(steps).toEqual(['lock', 'save', 'unlock']);
	});

	it('saves an open note that stays where it is, as its links can change, but does not insist', async () => {
		const failing = async () => {
			throw new Error('conflict');
		};
		for (const save of [async () => {}, failing]) {
			const { steps, run } = setup({ path: 'b/n.md', save });
			await expect(run()).resolves.toBe('done');
			expect(steps).toEqual(['save', 'rename', 'open done']);
			unregister();
		}
	});

	it('ends when the new path cannot be opened', async () => {
		const { steps, run } = setup({
			open: () => {
				throw new Error('no');
			}
		});
		await expect(run()).rejects.toThrow('no');
		expect(steps).toEqual(['lock', 'save', 'rename', 'unlock']);
	});
});

describe('isSavedNow', () => {
	let unregister = () => {};
	afterEach(() => {
		unregister();
		vi.useRealTimers();
	});

	function edit(save: () => Promise<void>) {
		const saved = vi.fn(save);
		unregister = registerOpenEditor({ path: () => 'a.md', save: saved, moving: () => () => {} });
		return saved;
	}

	it('saves the note first, and no other one', async () => {
		const steps: string[] = [];
		const save = edit(async () => void steps.push('save'));
		const hasUnsaved = async () => !steps.push('look');
		await expect(isSavedNow('a.md', hasUnsaved)).resolves.toBe(true);
		expect(steps).toEqual(['save', 'look']);
		await expect(isSavedNow('b.md', hasUnsaved)).resolves.toBe(true);
		expect(save).toHaveBeenCalledTimes(1);
	});

	it('says when the note could not be saved', async () => {
		await expect(isSavedNow('a.md', async () => true)).resolves.toBe(false);
		edit(async () => {
			throw new Error('conflict');
		});
		await expect(isSavedNow('a.md', async () => false)).resolves.toBe(false);
		unregister();
		vi.useFakeTimers();
		edit(() => new Promise(() => {}));
		const saved = isSavedNow('a.md', async () => false);
		await vi.advanceTimersByTimeAsync(SAVED_WITHIN_MS);
		await expect(saved).resolves.toBe(false);
	});
});
