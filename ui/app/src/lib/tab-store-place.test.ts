// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { tabStore } from './tab-store.svelte';

// The tests do not run the compiler of Svelte.
vi.hoisted(() => vi.stubGlobal('$state', <T>(value: T) => value));
vi.mock('./stores.svelte', () => ({ vaultStore: { currentVault: '', notes: [] } }));

describe('the place that a link leads to', () => {
	beforeEach(() => {
		tabStore.selectNote('a.md');
		tabStore.selectNote('b.md', 'Far');
	});

	it('is there for that note, and once', () => {
		expect(tabStore.takePlace('a.md')).toBeNull();
		expect(tabStore.takePlace('b.md')).toBe('Far');
		expect(tabStore.takePlace('b.md')).toBeNull();
	});

	it.each<[string, () => void]>([
		['another tab', () => tabStore.switchToTab(0)],
		['a closed tab', () => tabStore.closeActiveTab()],
		['another mode', () => tabStore.toggleViewMode()],
		['the same note without a place', () => tabStore.selectNote('b.md')]
	])('is not for a later opening: %s', (_, act) => {
		act();
		tabStore.switchToTab(1);
		expect(tabStore.takePlace('b.md')).toBeNull();
	});

	it('goes with a note that gets another name', () => {
		tabStore.rewritePaths((path) => path.replace('b.md', 'c.md'));
		expect(tabStore.takePlace('c.md')).toBe('Far');
	});
});
