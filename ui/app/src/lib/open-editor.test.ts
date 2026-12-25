import { afterEach, describe, expect, it, vi } from 'vitest';

import { NotSavedError, registerOpenEditor, renameWhenSaved } from './open-editor.ts';

describe('renameWhenSaved', () => {
	let unregister = () => {};
	afterEach(() => unregister());

	function setup({ save = async () => {}, queued = false, path = 'a/n.md' } = {}) {
		const steps: string[] = [];
		unregister = registerOpenEditor({
			path: () => path,
			save: async () => {
				steps.push('save');
				await save();
			},
			setReadOnly: (readOnly) => steps.push(readOnly ? 'lock' : 'unlock')
		});
		const run = () =>
			renameWhenSaved({
				isMoved: (candidate) => candidate.startsWith('a/'),
				hasQueuedSaves: async () => queued,
				rename: async () => {
					steps.push('rename');
					return 'done';
				}
			});
		return { steps, run };
	}

	it('saves the open note first, and nobody types meanwhile', async () => {
		const { steps, run } = setup();
		await expect(run()).resolves.toBe('done');
		expect(steps).toEqual(['lock', 'save', 'rename', 'unlock']);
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

	it('does not rename while a save waits for the daemon', async () => {
		const { steps, run } = setup({ queued: true });
		await expect(run()).rejects.toBeInstanceOf(NotSavedError);
		expect(steps).toEqual(['lock', 'save', 'unlock']);
	});

	it('leaves an open note alone that stays where it is', async () => {
		const save = vi.fn();
		const { steps, run } = setup({ path: 'b/n.md', save });
		await expect(run()).resolves.toBe('done');
		expect(steps).toEqual(['rename']);
	});
});
