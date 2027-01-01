import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { isAffected, Reloads, type VaultChange } from './note-reload';

describe('isAffected', () => {
	const page = { path: 'a.md', hash: 'one', files: new Set(['a.md', 'in/b.md']), isMissingSome: false, others: [] };
	const change = (path: string, more: Partial<Exclude<VaultChange, 'any'>> = {}) => ({ paths: [path], hasNewNames: false, ...more });

	it.each([
		['the note', change('a.md', { hash: 'two' }), true],
		['the note, by nobody knows whom', change('a.md'), true],
		['what the page has already', change('a.md', { hash: 'one' }), false],
		['a note that is embedded', change('in/b.md', { hash: 'one' }), true],
		['another note', change('b.md', { hash: 'two' }), false],
		['another note that is new', change('b.md', { hasNewNames: true }), false],
		['a note that has moved', { paths: ['c.md', 'in/b.md'], hasNewNames: true }, true],
		['anything', 'any', true]
	] as [string, VaultChange, boolean][])('%s', (_, change, expected) => {
		expect(isAffected(page, change)).toBe(expected);
	});

	it('looks at new notes if one is missing', () => {
		const missing = { ...page, isMissingSome: true };
		expect(isAffected(missing, change('c.md', { hasNewNames: true }))).toBe(true);
		expect(isAffected(missing, change('c.md'))).toBe(false);
	});

	it('looks at a note with the name of a picture that is shown', () => {
		const shown = { ...page, others: ['../in/Chart 1.png', 'x.pdf#page=2'] };
		const titleOf = (path: string) => (path === 't.md' ? 'X.pdf' : 'other');
		const isIt = (path: string) => isAffected(shown, change(path, { hash: 'one' }), titleOf);
		expect(['c/chart 1.png.md', 't.md', 'chart 1.md', 'u.md', 'chart.png.md'].map(isIt)).toEqual([true, true, false, false, false]);
	});
});

describe('Reloads', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	/** Each load takes `time`. */
	function make(time = 0) {
		const state = { loads: [] as number[], running: 0, isSeen: true };
		const start = Date.now();
		const load = async () => {
			expect(++state.running).toBe(1);
			state.loads.push(Date.now() - start);
			await new Promise((done) => setTimeout(done, time));
			state.running -= 1;
		};
		return { state, reloads: new Reloads(load, () => state.isSeen) };
	}

	it('makes one load of many changes', async () => {
		const { state, reloads } = make();
		for (let i = 0; i < 100; i += 1) {
			reloads.ask();
			await vi.advanceTimersByTimeAsync(10);
		}
		expect(state.loads).toEqual([]);
		await vi.advanceTimersByTimeAsync(10_000);
		expect(state.loads).toEqual([1190]);
	});

	it.each([
		[10, 2000],
		[1000, 5000]
	])('loads now and then while the note changes all the time, if a load takes %i ms', async (time, apart) => {
		const { state, reloads } = make(time);
		for (let i = 0; i < 300; i += 1) {
			reloads.ask();
			await vi.advanceTimersByTimeAsync(100);
		}
		expect(state.loads.length).toBeGreaterThan(4);
		for (const [at, load] of state.loads.entries()) {
			const wait = load - (state.loads[at - 1] ?? 0);
			expect(wait).toBeGreaterThanOrEqual(at === 0 ? 2000 : 0.75 * apart);
			expect(wait).toBeLessThanOrEqual(apart + 200);
		}
		// The last change is on the page.
		await vi.advanceTimersByTimeAsync(10_000);
		expect(state.loads.at(-1)).toBeGreaterThanOrEqual(29_900);
	});

	it('is never old for long, however long a load takes', async () => {
		const { state, reloads } = make(60_000);
		reloads.ask();
		await vi.advanceTimersByTimeAsync(1000);
		reloads.ask();
		// The first load began after 200 ms.
		await vi.advanceTimersByTimeAsync(60_200 + 10_000 - 1000 - 100);
		expect(state.loads).toEqual([200]);
		await vi.advanceTimersByTimeAsync(200);
		expect(state.loads).toEqual([200, 70_200]);
	});

	it('waits until the page is seen', async () => {
		const { state, reloads } = make();
		state.isSeen = false;
		reloads.ask();
		await vi.advanceTimersByTimeAsync(5000);
		reloads.wake();
		await vi.advanceTimersByTimeAsync(5000);
		expect(state.loads).toEqual([]);
		state.isSeen = true;
		reloads.wake();
		await vi.advanceTimersByTimeAsync(0);
		expect(state.loads).toEqual([10_000]);
		reloads.wake();
		await vi.advanceTimersByTimeAsync(5000);
		expect(state.loads).toHaveLength(1);
	});

	it('forgets what was asked for another note', async () => {
		const { state, reloads } = make();
		reloads.ask();
		reloads.forget();
		await vi.advanceTimersByTimeAsync(5000);
		expect(state.loads).toEqual([]);
	});
});
