import { afterEach, describe, expect, it, vi } from 'vitest';
import { chooseNewPage, NEW_PAGE_KEY, wantsNewPage } from './new-page';

const withValue = (value: string | null) =>
	vi.stubGlobal('localStorage', { getItem: (key: string) => (key === NEW_PAGE_KEY ? value : null) });

afterEach(() => vi.unstubAllGlobals());

describe('wantsNewPage', () => {
	it.each([
		[null, true],
		// From the days when it had to be turned on.
		['1', true],
		['0', false]
	])('with %s in the browser it is %s', (value, wanted) => {
		withValue(value);
		expect(wantsNewPage()).toBe(wanted);
	});

	it('does not need a storage', () => {
		vi.stubGlobal('localStorage', {
			getItem() {
				throw new Error('not allowed');
			}
		});
		expect(wantsNewPage()).toBe(true);
		expect(() => chooseNewPage(false)).not.toThrow();
	});

	it('is what was chosen', () => {
		const kept = new Map<string, string>();
		vi.stubGlobal('localStorage', {
			getItem: (key: string) => kept.get(key) ?? null,
			setItem: (key: string, value: string) => kept.set(key, value),
			removeItem: (key: string) => kept.delete(key)
		});
		chooseNewPage(false);
		expect(wantsNewPage()).toBe(false);
		chooseNewPage(true);
		expect(wantsNewPage()).toBe(true);
		expect(kept.size).toBe(0);
	});
});
