import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

beforeEach(() => {
	vi.useFakeTimers();
	vi.stubGlobal('$state', <T>(value: T) => value);
	vi.stubGlobal('crypto', {
		randomUUID: vi.fn(() => 'toast-id')
	});
});

afterEach(() => {
	vi.runOnlyPendingTimers();
	vi.useRealTimers();
	vi.unstubAllGlobals();
	vi.resetModules();
});

describe('toastStore', () => {
	it('adds a toast and auto-dismisses it after four seconds', async () => {
		const { toastStore } = await import('./toast-store.svelte.ts');

		toastStore.add('Copied note as HTML.');

		expect(toastStore.toasts).toEqual([
			{ id: 'toast-id', message: 'Copied note as HTML.', type: 'success' }
		]);

		await vi.advanceTimersByTimeAsync(4000);

		expect(toastStore.toasts).toEqual([]);
	});

	it('keeps a toast as long as it is told to', async () => {
		const { LONG_TOAST_MS, toastStore } = await import('./toast-store.svelte.ts');

		toastStore.add('Names of notes', 'warning', LONG_TOAST_MS);

		await vi.advanceTimersByTimeAsync(LONG_TOAST_MS - 1);
		expect(toastStore.toasts).toHaveLength(1);
		await vi.advanceTimersByTimeAsync(1);
		expect(toastStore.toasts).toEqual([]);
	});

	it('dismisses a toast immediately when requested', async () => {
		const { toastStore } = await import('./toast-store.svelte.ts');

		toastStore.add('Select a vault first.', 'warning');
		toastStore.dismiss('toast-id');

		expect(toastStore.toasts).toEqual([]);
	});
});
