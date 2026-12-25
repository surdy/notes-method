import { afterEach, describe, expect, it, vi } from 'vitest';

import {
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
		open = async () => {},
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
				open: async (result) => {
					await open();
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

	it('leaves an open note alone that stays where it is', async () => {
		const save = vi.fn();
		const { steps, run } = setup({ path: 'b/n.md', save });
		await expect(run()).resolves.toBe('done');
		expect(steps).toEqual(['rename', 'open done']);
	});

	it('ends only when the new path is open, however long that takes', async () => {
		let end = () => {};
		const { steps, run } = setup({ open: () => new Promise((resolve) => (end = resolve)) });
		const renamed = run();
		await vi.waitFor(() => expect(steps).toContain('rename'));
		await new Promise((resolve) => setTimeout(resolve, 20));
		expect(steps).not.toContain('unlock');
		end();
		await renamed;
		expect(steps.at(-1)).toBe('unlock');
	});

	it('ends when the new path cannot be opened', async () => {
		const { steps, run } = setup({ open: () => Promise.reject(new Error('no')) });
		await expect(run()).rejects.toThrow('no');
		expect(steps).toEqual(['lock', 'save', 'rename', 'unlock']);
	});
});
