import { afterEach, expect, it, vi } from 'vitest';

import { listNotes, type NoteSummary } from './api';
import { vaultStore } from './stores.svelte';

// Svelte is not compiled here, and nothing draws the store.
vi.hoisted(() => Object.assign(globalThis, { $state: (value: unknown) => value }));
vi.mock('./api', async (original) => ({ ...(await original<object>()), listNotes: vi.fn() }));
vi.mock('./stores/api-errors.svelte.ts', () => ({ clearApiError() {}, reportApiError() {} }));

afterEach(() => {
	vaultStore.currentVault = '';
	vaultStore.notes = [];
});

it('leaves out the list of a vault that is not shown any more', async () => {
	const answers = new Map<string, (notes: NoteSummary[]) => void>();
	vi.mocked(listNotes).mockImplementation(
		(vault) => new Promise((resolve) => answers.set(vault, resolve))
	);
	const note = (path: string) => ({ path, title: path, tags: [] }) as unknown as NoteSummary;

	vaultStore.currentVault = 'slow';
	const slow = vaultStore.loadNotes();
	vaultStore.currentVault = 'quick';
	const quick = vaultStore.loadNotes();
	answers.get('slow')?.([note('Slow.md')]);
	await slow;
	expect(vaultStore.notes).toEqual([]);
	expect(vaultStore.loading).toBe(true);

	answers.get('quick')?.([note('Quick.md')]);
	await quick;
	expect(vaultStore.notes.map(({ path }) => path)).toEqual(['Quick.md']);
	expect(vaultStore.loading).toBe(false);
});
