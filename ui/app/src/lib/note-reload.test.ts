import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { isAffected, NamesOnPage, Reloads, type VaultChange } from './note-reload';

describe('isAffected', () => {
	const page = { path: 'a.md', hash: 'one', files: new Set(['a.md', 'in/b.md']), isMissingSome: false };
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
});

describe('NamesOnPage', () => {
	/** A list is the names in it. */
	type List = string[];
	const areSame = (links: string[], before: List, after: List) => links.every((it) => before.includes(it) === after.includes(it));
	const links = ['a.png'];
	const [old, gone, same] = [['a.png', 'n'], ['n'], ['a.png']];

	/** A page with `a.png` that was asked for with `old`. */
	function shown() {
		const names = new NamesOnPage<List>(areSame);
		names.end(names.ask(old), true);
		return names;
	}

	it('sees a list with other names, also again and again until a page arrives', () => {
		const names = shown();
		expect(names.hasOther(links, old)).toBe(false);
		expect(names.hasOther(links, same)).toBe(false);
		expect(names.hasOther(links, gone)).toBe(true);
		names.end(names.ask(gone), false);
		expect(names.hasOther(links, gone)).toBe(true);
		expect(names.hasOther(links, [...gone])).toBe(true);
		names.end(names.ask(gone), true);
		expect(names.hasOther(links, [...gone])).toBe(false);
		expect(names.hasOther(links, same)).toBe(true);
	});

	it('takes a list that could not be had for one with other names', () => {
		const names = shown();
		names.miss();
		expect(names.hasOther(links, old)).toBe(true);
		names.end(names.ask(old), false);
		expect(names.hasOther(links, old)).toBe(true);
		names.end(names.ask(old), true);
		expect(names.hasOther(links, old)).toBe(false);
	});

	it('asks for no page that is on its way, but for what came after that', () => {
		const names = shown();
		let asked = names.ask(gone);
		expect(names.hasOther(links, [...gone])).toBe(false);
		expect(names.hasOther(links, same)).toBe(true);
		names.end(asked, true);
		expect(names.hasOther(links, same)).toBe(true);

		asked = names.ask(same);
		names.miss();
		expect(names.hasOther(links, same)).toBe(true);
		names.end(asked, true);
		expect(names.hasOther(links, same)).toBe(true);
	});

	it('does not count a page in whose place another one was asked for', () => {
		const names = shown();
		const first = names.ask(gone);
		const second = names.ask(same);
		names.end(first, true);
		expect(names.hasOther(links, same)).toBe(false);
		names.end(second, false);
		expect(names.hasOther(links, gone)).toBe(true);
	});

	it('compares with the first list if the page came before it', () => {
		for (const isShown of [true, false]) {
			const names = new NamesOnPage<List>(areSame);
			const asked = names.ask([]);
			if (isShown) names.end(asked, true);
			expect(names.hasOther(isShown ? links : [], old)).toBe(false);
			names.end(asked, true);
			expect(names.hasOther(links, same)).toBe(false);
			expect(names.hasOther(links, gone)).toBe(true);
		}
	});

	it('has nothing to say of a page without embeds or that is not there yet', () => {
		const names = shown();
		names.miss();
		expect(names.hasOther([], gone)).toBe(false);
		names.forget();
		expect(names.hasOther(links, gone)).toBe(false);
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
