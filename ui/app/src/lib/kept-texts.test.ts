import { get } from 'svelte/store';
import { describe, expect, it, vi } from 'vitest';

import { KeptTexts } from './kept-texts.ts';

const TEXT = { vault: 'v', path: 'a.md', hash: 'v0' };
const FAILED = { kind: 'other', message: 'no' } as const;

/** A storage with room for so many entries, which ends its page after so many changes. */
function setup(room = Infinity) {
	const entries = new Map<string, string>();
	const state = { room, changesLeft: Infinity };
	const change = (work: () => void) => {
		if ((state.changesLeft -= 1) >= 0) work();
	};
	const storage = {
		get length() {
			return entries.size;
		},
		key: (index: number) => [...entries.keys()][index] ?? null,
		getItem: (key: string) => entries.get(key) ?? null,
		removeItem: (key: string) => change(() => entries.delete(key)),
		setItem: (key: string, value: string) => {
			const texts = [...entries.keys()].filter((key) => key.startsWith('notesmith:kept:'));
			if (key.startsWith('notesmith:kept:') && texts.length >= state.room) throw new Error('full');
			change(() => entries.set(key, value));
		}
	};
	return { entries, state, page: () => new KeptTexts(storage) };
}

const textsOf = (kept: KeptTexts) => kept.all().map(({ text, failed }) => (failed ? `${text}: ${failed.kind}` : text));

describe('the kept texts', () => {
	it('have another id after each change, and only the last one is there', () => {
		const { page, entries } = setup();
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		kept.fail(one, FAILED);
		const two = kept.put({ ...TEXT, text: 'two' }, one);
		expect(two).not.toBe(one);
		expect(textsOf(page())).toEqual(['two']);
		expect(entries.size).toBe(1);
		// What comes late for the one before changes nothing.
		kept.fail(one, FAILED);
		kept.remove(one);
		expect(textsOf(page())).toEqual(['two']);
	});

	it('never bring an older text back, wherever the page ends', () => {
		for (let changes = 0; changes < 12; changes += 1) {
			const { page, state } = setup();
			const first = page();
			const one = first.put({ ...TEXT, text: 'one' });
			first.fail(one, FAILED);
			// The page ends before "one" is removed.
			state.changesLeft = 1;
			first.put({ ...TEXT, text: 'two' }, one);
			state.changesLeft = changes;
			const second = page();
			expect(textsOf(second)).toEqual(['two']);
			const three = second.put({ ...TEXT, text: 'three' }, second.all()[0].id);
			const before = textsOf(page());
			expect(before).toEqual([changes === 0 ? 'two' : 'three']);
			second.remove(three);
			expect(before).toEqual(expect.arrayContaining(textsOf(page())));
		}
	});

	it('still wait for the user if the page ends while they are removed', () => {
		const { page, state } = setup();
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		kept.fail(one, FAILED);
		state.changesLeft = 1;
		kept.remove(one);
		// Without its mark, the next page would send it.
		expect(textsOf(page())).not.toContain('one');
	});

	it('are all gone when the last one is removed after a crash', () => {
		const { page, state, entries } = setup();
		const one = page().put({ ...TEXT, text: 'one' });
		page().fail(one, FAILED);
		state.changesLeft = 1;
		page().put({ ...TEXT, text: 'two' }, one);
		state.changesLeft = Infinity;
		page().remove(page().all()[0].id);
		expect([...entries.keys()]).toEqual([]);
	});

	it('take the place of the one before if there is no room for both', () => {
		const { page, state } = setup(1);
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		const two = kept.put({ ...TEXT, text: 'two' }, one);
		expect(textsOf(page())).toEqual(['two']);
		expect(kept.outliveThisPage()).toBe(true);
		// Not that of another window. Then it is only here, and that one stays.
		const other = page();
		const three = other.put({ ...TEXT, text: 'three' }, two);
		expect(textsOf(page())).toEqual(['two']);
		expect(textsOf(other)).toEqual(['three']);
		expect(other.outliveThisPage()).toBe(false);
		state.room = 2;
		other.fail(three, FAILED);
		expect(textsOf(page())).toEqual(['three: other']);
		expect(other.outliveThisPage()).toBe(true);
	});

	it('bring nothing back when one takes the place of another that did not remove the one before', () => {
		const { page, state, entries } = setup();
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		state.changesLeft = 1;
		const two = kept.put({ ...TEXT, text: 'two' }, one);
		state.changesLeft = Infinity;
		expect(entries.size).toBe(2);
		state.room = 1;
		kept.put({ ...TEXT, text: 'three' }, two);
		expect(textsOf(page())).toEqual(['three']);
	});

	it('stay here if the storage takes none of them any more', () => {
		const { page, state } = setup(1);
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		state.room = 0;
		// Nothing fits any more, not even that one. So it is at least still here.
		kept.put({ ...TEXT, text: 'two' }, one);
		expect(textsOf(kept)).toEqual(['two']);
		expect(kept.outliveThisPage()).toBe(false);
	});

	it('of an older app are gone on with, and a newer text of it is another one', () => {
		const { page, entries } = setup();
		const old = (text: string) => {
			const entry = { id: 'old', page: 'gone', at: 1, ...TEXT, text, failed: FAILED };
			entries.set('notesmith:kept-text:old', JSON.stringify(entry));
		};
		old('one');
		const kept = page();
		const [one] = kept.all();
		expect(one).toMatchObject({ text: 'one', page: 'gone', failed: FAILED });
		old('two');
		kept.remove(one.id);
		kept.fail(one.id, FAILED);
		expect(textsOf(kept)).toEqual(['two: other']);
		kept.put({ ...TEXT, text: 'three' }, kept.all()[0].id);
		expect(textsOf(kept)).toEqual(['three']);
		expect(entries.size).toBe(1);
	});

	it('leave alone what nobody can read', () => {
		const { page, entries } = setup();
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		const broken = ['notesmith:kept:x', 'notesmith:kept-text:x', 'notesmith:kept-mark:x', `notesmith:kept-mark:${one}`];
		for (const [index, key] of broken.entries()) entries.set(key, ['{', 'null', '7', '[]'][index]);
		expect(textsOf(kept)).toEqual(['one']);
		kept.removeOldMarks();
		kept.refresh();
		kept.remove('y');
		expect([...entries.keys()]).toEqual(expect.arrayContaining(broken));
		kept.remove(one);
		expect(kept.all()).toEqual([]);
	});

	it('leave no marks behind for long', () => {
		vi.useFakeTimers();
		const { page, entries } = setup();
		const kept = page();
		const one = kept.put({ ...TEXT, text: 'one' });
		kept.fail(one, FAILED);
		entries.set('notesmith:kept-mark:late', JSON.stringify({ failed: FAILED, at: Date.now() }));
		kept.removeOldMarks();
		expect(entries.size).toBe(3);
		vi.advanceTimersByTime(25 * 60 * 60 * 1000);
		kept.removeOldMarks();
		expect(entries.has('notesmith:kept-mark:late')).toBe(false);
		expect(textsOf(kept)).toEqual(['one: other']);
		vi.useRealTimers();
	});

	it('leave no marks behind when the storage does not take them', () => {
		const { page, state, entries } = setup(0);
		const kept = page();
		let id: string | undefined;
		for (const text of ['one', 'two', 'three']) {
			id = kept.put({ ...TEXT, text }, id);
			kept.fail(id, FAILED);
			expect(textsOf(kept)).toEqual([`${text}: other`]);
		}
		expect([...entries.keys()]).toEqual([]);
		// Once there is room, both are stored, and both go again.
		state.room = 1;
		kept.fail(id!, FAILED);
		expect(textsOf(page())).toEqual(['three: other']);
		expect(entries.size).toBe(2);
		kept.remove(id!);
		expect([...entries.keys()]).toEqual([]);
	});

	it('change nothing on the screen when another window writes', () => {
		const { page } = setup();
		const [kept, other] = [page(), page()];
		kept.fail(kept.put({ ...TEXT, text: 'one' }), FAILED);
		let changes = 0;
		const stop = kept.failed.subscribe(() => (changes += 1));
		other.put({ ...TEXT, text: 'three' }, other.put({ ...TEXT, text: 'two' }));
		kept.refresh();
		expect(changes).toBe(1);
		expect(get(kept.failed)).toHaveLength(1);
		stop();
	});
});
