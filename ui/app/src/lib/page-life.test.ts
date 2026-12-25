import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { lifeEnds, showLife } from './page-life.ts';

describe('a page of a browser without locks', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	function setup() {
		const entries = new Map<string, string>();
		const storage = {
			getItem: (key: string) => entries.get(key) ?? null,
			setItem: (key: string, value: string) => void entries.set(key, value),
			removeItem: (key: string) => void entries.delete(key)
		};
		const end = showLife(storage, 'one');
		const state = { isGone: false };
		const look = () => void lifeEnds(storage, 'one').then(() => (state.isGone = true));
		return { entries, storage, end, state, look };
	}

	it('is there for as long as it lives', async () => {
		const { state, look } = setup();
		look();
		await vi.advanceTimersByTimeAsync(3_600_000);
		expect(state.isGone).toBe(false);
	});

	it('is gone soon after it said so', async () => {
		const { entries, state, look, end } = setup();
		look();
		await vi.advanceTimersByTimeAsync(20_000);
		end();
		await vi.advanceTimersByTimeAsync(10_000);
		expect(state.isGone).toBe(true);
		expect(entries.size).toBe(0);
	});

	it('is gone at once if it said so before, or never was there', async () => {
		const { storage, end, state, look } = setup();
		end();
		look();
		await vi.advanceTimersByTimeAsync(0);
		expect(state.isGone).toBe(true);
		await lifeEnds(storage, 'unknown');
	});

	it('is gone some minutes after a crash', async () => {
		const { entries, storage } = setup();
		vi.clearAllTimers();
		let isGone = false;
		void lifeEnds(storage, 'one').then(() => (isGone = true));
		await vi.advanceTimersByTimeAsync(140_000);
		expect(isGone).toBe(false);
		await vi.advanceTimersByTimeAsync(10_000);
		expect(isGone).toBe(true);
		expect(entries.size).toBe(0);
	});

	it('is there also if its timers run only once a minute', async () => {
		const { storage } = setup();
		vi.clearAllTimers();
		let signs = 100;
		setInterval(() => storage.setItem('notesmith:page-lives:one', String((signs += 1))), 60_000);
		let isGone = false;
		void lifeEnds(storage, 'one').then(() => (isGone = true));
		await vi.advanceTimersByTimeAsync(3_600_000);
		expect(isGone).toBe(false);
	});
});
