import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

beforeEach(() => {
	vi.stubGlobal('$state', <T>(value: T) => value);
});

afterEach(() => {
	vi.unstubAllGlobals();
	vi.resetModules();
});

describe('inputPalette', () => {
	it('opens a request and advances through each step before completing', async () => {
		const onComplete = vi.fn();
		const { inputPalette } = await import('./input-palette.svelte.ts');

		inputPalette.open({
			steps: [
				{ mode: 'text', label: 'Note title', required: true },
				{
					mode: 'list',
					label: 'Folder',
					items: [{ id: 'Inbox', label: 'Inbox' }]
				}
			],
			onComplete
		});

		expect(inputPalette.request?.steps).toHaveLength(2);
		expect(inputPalette.currentStep).toBe(0);
		expect(inputPalette.values).toEqual([null, null]);

		inputPalette.submitStep('Quarterly plan');

		expect(inputPalette.currentStep).toBe(1);
		expect(inputPalette.values).toEqual(['Quarterly plan', null]);

		await inputPalette.submitStep('Inbox');

		expect(onComplete).toHaveBeenCalledWith(['Quarterly plan', 'Inbox']);
		expect(inputPalette.request).toBeNull();
		expect(inputPalette.currentStep).toBe(0);
		expect(inputPalette.values).toEqual([]);
	});

	it('keeps required text steps open when submitted blank', async () => {
		const onComplete = vi.fn();
		const { inputPalette } = await import('./input-palette.svelte.ts');

		inputPalette.open({
			steps: [{ mode: 'text', label: 'Capture text', required: true }],
			onComplete
		});

		await inputPalette.submitStep('   ');

		expect(inputPalette.currentStep).toBe(0);
		expect(inputPalette.request).not.toBeNull();
		expect(onComplete).not.toHaveBeenCalled();
	});

	it('cancels the active request and calls onCancel', async () => {
		const onCancel = vi.fn();
		const { inputPalette } = await import('./input-palette.svelte.ts');

		inputPalette.open({
			steps: [{ mode: 'text', label: 'Note title' }],
			onComplete: vi.fn(),
			onCancel
		});

		inputPalette.cancel();

		expect(onCancel).toHaveBeenCalledOnce();
		expect(inputPalette.request).toBeNull();
		expect(inputPalette.values).toEqual([]);
	});

	it('keeps a draft until it is saved, and gives it back', async () => {
		vi.spyOn(console, 'error').mockImplementation(() => {});
		const { inputPalette } = await import('./input-palette.svelte.ts');
		const answers: { resolve: () => void; reject: (cause: Error) => void }[] = [];
		const open = (key = 'capture:v') =>
			inputPalette.open({
				steps: [
					{ mode: 'text', label: 'Text', required: true },
					{ mode: 'text', label: 'Folder', defaultValue: 'Inbox' }
				],
				onComplete: () =>
					new Promise<void>((resolve, reject) => answers.push({ resolve, reject })),
				draft: { key, failure: 'Failed to capture note.' }
			});
		open();
		expect(inputPalette.restored).toBe(false);
		inputPalette.type('a thought');
		inputPalette.cancel();
		expect(inputPalette.request).toBeNull();
		open('capture:other');
		expect(inputPalette.typed).toEqual({});

		open();
		expect(inputPalette.typed).toEqual({ Text: 'a thought' });
		expect(inputPalette.restored).toBe(true);
		await inputPalette.submitStep('a thought');
		let saving = inputPalette.submitStep('Inbox');
		expect(inputPalette.saving).toBe(true);
		inputPalette.cancel();
		await inputPalette.submitStep('Inbox');
		expect(answers).toHaveLength(1);
		answers[0].reject(new Error('down'));
		await saving;
		expect(inputPalette.currentStep).toBe(0);
		expect(inputPalette.typed).toEqual({ Text: 'a thought' });
		expect(inputPalette.error).toContain('Failed to capture note.');

		await inputPalette.submitStep('a thought');
		saving = inputPalette.submitStep('Inbox');
		answers[1].resolve();
		await saving;
		expect(inputPalette.request).toBeNull();
		open();
		expect(inputPalette.typed).toEqual({});
	});

	it('forgets a draft for good when the user starts over', async () => {
		const { inputPalette } = await import('./input-palette.svelte.ts');
		const open = () =>
			inputPalette.open({
				steps: [{ mode: 'text', label: 'Text' }],
				onComplete: vi.fn(),
				draft: { key: 'over', failure: 'Failed.' }
			});
		open();
		inputPalette.type('not that');
		inputPalette.cancel();
		open();
		inputPalette.startOver();
		inputPalette.cancel();
		open();
		expect(inputPalette.typed).toEqual({});
		expect(inputPalette.restored).toBe(false);
	});

	it('leaves the form alone that was opened while another one was being saved', async () => {
		vi.spyOn(console, 'error').mockImplementation(() => {});
		const { inputPalette } = await import('./input-palette.svelte.ts');
		const { toastStore } = await import('./toast-store.svelte.ts');
		const answers: { resolve: () => void; reject: (cause: Error) => void }[] = [];
		const open = (key: string) =>
			inputPalette.open({
				steps: [{ mode: 'text', label: 'Text' }],
				onComplete: () =>
					new Promise<void>((resolve, reject) => answers.push({ resolve, reject })),
				draft: { key, failure: 'Failed.' }
			});
		open('a');
		const saving = inputPalette.submitStep('of a');
		open('b');
		inputPalette.type('of b');
		answers[0].reject(new Error('down'));
		await saving;
		expect(inputPalette.typed).toEqual({ Text: 'of b' });
		expect(inputPalette.error).toBe('');
		expect(toastStore.toasts).toHaveLength(1);
		open('a');
		expect(inputPalette.typed).toEqual({ Text: 'of a' });
	});
});
