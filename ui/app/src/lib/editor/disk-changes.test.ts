import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ApiError } from '../api/core.ts';
import { DiskChanges, type DiskNotice, type WatchedNote } from './disk-changes.ts';

const GONE = new ApiError('Note not found: a.md', 404, 'Note not found: a.md');

/** An editor with one note. `disk` answers who looks: null, the version of others, or an error. */
function setup({ unsaved = false } = {}) {
	const state = {
		unsaved,
		disk: null as string | null | Error,
		notice: null as DiskNotice | null,
		/** What happened, in this order. */
		log: [] as string[],
		again: () => {},
		currentHash: async () => 'now'
	};
	const newNote = (path = 'a.md') => ({
		path,
		hash: 'v0',
		isUnsaved: () => state.unsaved,
		changeByOthers: vi.fn(async () => {
			state.log.push('look');
			const { disk } = state;
			if (disk instanceof Error) throw disk;
			return disk;
		}),
		replace: vi.fn((hash: string) => void state.log.push(`replace ${hash}`)),
		flush: vi.fn(async () => void state.log.push('flush'))
	});
	const open = { note: newNote() as ReturnType<typeof newNote> | null };
	const changes = new DiskChanges<WatchedNote>({
		note: () => open.note,
		show: (notice) => (state.notice = notice),
		upToDate: () => state.log.push('up to date'),
		load: async (_note, discard) => void state.log.push(discard ? 'discard and load' : 'load'),
		stopLoad: () => state.log.push('stop load'),
		lock: () => {},
		failed: (_cause, again) => {
			state.log.push('failed');
			state.again = again;
		},
		currentHash: () => state.currentHash()
	});
	return { state, open, changes, newNote };
}

const settle = () => vi.advanceTimersByTimeAsync(0);

describe('changes of the open note on the disk', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	it('loads a change by others only after a look', async () => {
		const { state, changes } = setup();
		state.disk = 'v1';
		changes.heard('a.md', 'v1');
		expect(state.log).toEqual(['look']);
		await settle();
		expect(state.log).toEqual(['look', 'load']);
	});

	it('does not load again what turns out to be an own text', async () => {
		const { state, changes } = setup();
		changes.heard('a.md', 'v1');
		await settle();
		expect(state.log).toEqual(['look', 'up to date']);
	});

	it('ignores other notes and its own version', async () => {
		const { state, changes } = setup();
		changes.heard('b.md', 'v1');
		changes.heard('a.md', 'v0');
		await settle();
		expect(state.log).toEqual([]);
	});

	it('asks the user if there is unsaved text', async () => {
		const { state, changes } = setup({ unsaved: true });
		state.disk = 'v2';
		changes.heard('a.md', 'v1');
		await settle();
		expect(state.notice).toEqual({ kind: 'changed', hash: 'v2' });
		expect(state.log).toEqual(['look']);
	});

	it.each(['saved', 'failed'])('looks once at changes heard while a save ran that %s', async (end) => {
		const { state, changes } = setup({ unsaved: end === 'failed' });
		state.disk = 'v2';
		changes.saving();
		changes.heard('a.md', 'v1');
		changes.heard('a.md', 'v2');
		await settle();
		expect(state.log).toEqual([]);
		if (end === 'saved') changes.saved('v1');
		else expect(changes.saveFailed(new ApiError('down', 503))).toBe(false);
		await settle();
		expect(state.log).toEqual(end === 'saved' ? ['look', 'load'] : ['look']);
		expect(state.notice).toEqual(end === 'saved' ? null : { kind: 'changed', hash: 'v2' });
	});

	it('does not look after a save if only that save was heard of', async () => {
		const { state, changes } = setup();
		changes.saving();
		changes.heard('a.md', 'v1');
		changes.saved('v1');
		await settle();
		expect(state.log).toEqual([]);
	});

	it('claims no change if the note cannot be read, and looks again after the next save', async () => {
		const { state, changes } = setup({ unsaved: true });
		state.disk = new ApiError('down', 500);
		changes.heard('a.md', 'v1');
		await settle();
		expect(state.notice).toBeNull();
		expect(state.log).toEqual(['look', 'failed']);
		state.disk = 'v3';
		changes.saving();
		changes.saved('v2');
		await settle();
		expect(state.notice).toEqual({ kind: 'changed', hash: 'v3' });
	});

	it('runs one look at a time, and one more for all that is heard meanwhile', async () => {
		const { state, open, changes } = setup({ unsaved: true });
		let end = () => {};
		open.note?.changeByOthers.mockImplementationOnce(async () => {
			await new Promise<void>((resolve) => (end = resolve));
			return null;
		});
		for (let i = 0; i < 100; i += 1) changes.heard('a.md', `v${i}`);
		await settle();
		expect(open.note?.changeByOthers).toHaveBeenCalledTimes(1);
		state.disk = 'v99';
		end();
		await settle();
		expect(open.note?.changeByOthers).toHaveBeenCalledTimes(2);
		expect(state.notice).toEqual({ kind: 'changed', hash: 'v99' });
	});

	it('looks again when asked to if the note could not be read', async () => {
		const { state, changes } = setup();
		state.disk = new ApiError('down', 500);
		changes.heard('a.md', 'v1');
		await settle();
		expect(state.notice).toBeNull();
		expect(state.log).toEqual(['look', 'failed']);
		state.disk = 'v1';
		state.again();
		await settle();
		expect(state.log).toEqual(['look', 'failed', 'look', 'load']);
	});

	it('saves the newer text and takes the notice away after an own text', async () => {
		const { state, changes } = setup({ unsaved: true });
		state.disk = 'v1';
		changes.heard('a.md', 'v1');
		await settle();
		expect(state.notice).not.toBeNull();
		state.disk = null;
		changes.heard('a.md', 'v2');
		await settle();
		expect(state.notice).toBeNull();
		expect(state.log).toEqual(['look', 'look', 'up to date', 'flush']);
	});

	it.each([
		[null, null],
		['v3', { kind: 'changed', hash: 'v3' }]
	])('looks after a save if a notice is open, and finds %s', async (disk, notice) => {
		const { state, changes } = setup({ unsaved: true });
		changes.saveFailed(new ApiError('conflict', 409));
		expect(state.notice).toEqual({ kind: 'changed', hash: undefined });
		state.disk = disk;
		changes.saved('v2');
		await settle();
		expect(state.notice).toEqual(notice);
	});

	it('keeps the version of the notice when a save is refused', async () => {
		const { state, changes } = setup({ unsaved: true });
		state.disk = 'v1';
		changes.heard('a.md', 'v1');
		await settle();
		changes.saveFailed(new ApiError('conflict', 409));
		expect(state.notice).toEqual({ kind: 'changed', hash: 'v1' });
	});

	it('replaces only the version of the notice', async () => {
		const { state, changes } = setup({ unsaved: true });
		state.disk = 'v1';
		changes.heard('a.md', 'v1');
		await settle();
		// Changed once more, which the user was not told.
		state.disk = 'v2';
		await changes.keepMine();
		expect(state.log).toEqual(['look', 'replace v1', 'flush']);
		expect(state.notice).toBeNull();
	});

	it('does not replace anything once another note is open', async () => {
		const { state, open, changes, newNote } = setup({ unsaved: true });
		changes.saveFailed(new ApiError('conflict', 409));
		const { note } = open;
		const end = changes.keepMine();
		open.note = newNote('b.md');
		await end;
		expect(note?.replace).not.toHaveBeenCalled();
		expect(open.note.replace).not.toHaveBeenCalled();
		expect(state.log).toEqual([]);
	});

	describe('does not replace what is heard of after “Keep mine”', () => {
		function agree() {
			const test = setup({ unsaved: true });
			test.changes.saveFailed(new ApiError('conflict', 409));
			let answer = (_hash: string) => {};
			test.state.currentHash = () => new Promise((resolve) => (answer = resolve));
			// The look takes longer than the request for the hash.
			test.open.note?.changeByOthers.mockImplementation(() => new Promise(() => {}));
			return { ...test, answer: (hash: string) => answer(hash) };
		}

		const ways: Record<string, (changes: DiskChanges<WatchedNote>) => unknown> = {
			'a change': (changes) => changes.heard('a.md', 'v2'),
			'a change without a version': (changes) => changes.heard('a.md'),
			'a change during a save': (changes) => {
				changes.saving();
				changes.heard('a.md', 'v2');
			},
			'a list without the note': (changes) => changes.listed([]),
			'a load': (changes) => changes.reload(true)
		};

		it.each(Object.keys(ways))('%s', async (way) => {
			const { state, open, changes, answer } = agree();
			const end = changes.keepMine();
			ways[way](changes);
			answer('v2');
			await end;
			expect(open.note?.replace).not.toHaveBeenCalled();
			expect(state.notice).toEqual({ kind: 'changed', hash: undefined });
		});

		it('a change while an older look still runs', async () => {
			const { open, changes, answer } = agree();
			void changes.look();
			const end = changes.keepMine();
			changes.heard('a.md', 'v2');
			answer('v2');
			await end;
			expect(open.note?.replace).not.toHaveBeenCalled();
		});

		it('what a look that already ran tells meanwhile', async () => {
			const { state, open, changes, answer } = agree();
			let found = (_hash: string) => {};
			open.note?.changeByOthers.mockImplementation(
				() => new Promise((resolve) => (found = resolve))
			);
			void changes.look();
			const end = changes.keepMine();
			found('v1');
			await settle();
			answer('v2');
			await end;
			expect(open.note?.replace).not.toHaveBeenCalled();
			expect(state.notice).toEqual({ kind: 'changed', hash: 'v1' });
		});

		it('but it does replace if nothing is heard', async () => {
			const { open, changes, answer } = agree();
			const end = changes.keepMine();
			answer('v1');
			await end;
			expect(open.note?.replace).toHaveBeenCalledWith('v1');
		});
	});

	describe('when a look is overtaken', () => {
		/** A look that waits, and then finds `found`. */
		function slowLook({ open, changes }: ReturnType<typeof setup>, found: string | null | Error) {
			let end = () => {};
			open.note?.changeByOthers.mockImplementationOnce(async () => {
				await new Promise<void>((resolve) => (end = resolve));
				if (found instanceof Error) throw found;
				return found;
			});
			void changes.look();
			return async () => {
				end();
				await settle();
			};
		}

		it.each([null, 'v1', new ApiError('down', 500)])(
			'by a save that finds the note gone, it does nothing (%s)',
			async (found) => {
				const test = setup({ unsaved: true });
				const { state, changes } = test;
				const end = slowLook(test, found);
				changes.saveFailed(GONE);
				await end();
				expect(state.notice).toEqual({ kind: 'gone' });
				expect(state.log).toEqual([]);
			}
		);

		it('by such a save, it still looks for what was heard meanwhile', async () => {
			const test = setup({ unsaved: true });
			const { state, changes } = test;
			const end = slowLook(test, 'v1');
			changes.heard('a.md', 'v0');
			changes.saveFailed(GONE);
			await end();
			expect(state.notice).toBeNull();
		});

		it.each([null, 'v1', GONE, new ApiError('down', 500)])(
			'by another note, it does nothing (%s)',
			async (found) => {
				const test = setup();
				const { state, open, changes, newNote } = test;
				const end = slowLook(test, found);
				open.note = newNote('b.md');
				changes.reset();
				await end();
				expect(state.notice).toBeNull();
				expect(state.log).toEqual([]);
			}
		);
	});

	describe('when the note is gone', () => {
		it.each([true, false])('says so at once (unsaved text: %s)', async (unsaved) => {
			const { state, changes } = setup({ unsaved });
			state.disk = GONE;
			changes.heard('a.md');
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
			expect(state.log).toEqual(['look']);
		});

		it('says so when a save finds out', () => {
			const { state, changes } = setup({ unsaved: true });
			expect(changes.saveFailed(GONE)).toBe(true);
			expect(state.notice).toEqual({ kind: 'gone' });
		});

		it('looks if the list of notes does not have it', async () => {
			const { state, changes } = setup();
			changes.listed(['a.md', 'b.md']);
			expect(state.log).toEqual([]);
			state.disk = GONE;
			changes.listed(['b.md']);
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
		});

		it('believes the disk and not the list', async () => {
			const { state, changes } = setup();
			changes.listed([]);
			await settle();
			expect(state.notice).toBeNull();
		});

		it('goes on once the note is back', async () => {
			const { state, changes } = setup({ unsaved: true });
			changes.saveFailed(GONE);
			state.disk = null;
			changes.heard('a.md', 'v0');
			await settle();
			expect(state.notice).toBeNull();
			expect(state.log).toEqual(['look', 'up to date', 'flush']);
		});

		it('still says so if the next look fails', async () => {
			const { state, changes } = setup({ unsaved: true });
			changes.saveFailed(GONE);
			state.disk = new ApiError('down', 500);
			await changes.look();
			expect(state.notice).toEqual({ kind: 'gone' });
			expect(state.log).toEqual(['look', 'failed']);
		});

		it('looks when a list has it again', async () => {
			const { state, changes } = setup();
			changes.gone();
			changes.listed(['a.md']);
			await settle();
			expect(state.notice).toBeNull();
		});

		it('looks again if a list came while it looked', async () => {
			const { state, open, changes } = setup();
			open.note?.changeByOthers.mockImplementationOnce(async () => {
				// Back again after the daemon read it.
				changes.listed(['a.md']);
				throw GONE;
			});
			changes.heard('a.md');
			await settle();
			expect(state.notice).toBeNull();
		});

		it('looks again if it was heard that the note is back while it looked', async () => {
			const { state, open, changes } = setup();
			open.note?.changeByOthers.mockImplementationOnce(async () => {
				changes.heard('a.md', 'v0');
				throw GONE;
			});
			changes.heard('a.md');
			await settle();
			expect(state.notice).toBeNull();
		});

		it('says so also while a save has no answer', async () => {
			const { state, changes } = setup({ unsaved: true });
			changes.saving();
			state.disk = GONE;
			changes.heard('a.md');
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
		});
	});

	it('waits for the save if a replaced note may be the text that is saved', async () => {
		const { state, changes } = setup({ unsaved: true });
		changes.saving();
		state.disk = 'v1';
		changes.heard('a.md');
		await settle();
		expect(state.notice).toBeNull();
		state.disk = 'v2';
		changes.saved('v1');
		await settle();
		expect(state.notice).toEqual({ kind: 'changed', hash: 'v2' });
	});

	it('looks also when an older version of its own is back', async () => {
		const { state, changes } = setup();
		changes.saving();
		changes.saved('v0');
		state.disk = 'older';
		changes.heard('a.md', 'older');
		await settle();
		expect(state.log).toEqual(['look', 'load']);
	});

	describe('while the version of others is loaded', () => {
		it.each([
			['deleted', undefined, GONE, { kind: 'gone' }, []],
			['back to the version on the screen', 'v0', null, null, ['up to date']],
			['changed again', 'v2', 'v2', null, ['load']]
		])('it stops the load if the note is %s', async (_how, hash, disk, notice, log) => {
			const { state, changes } = setup();
			state.disk = 'v1';
			changes.heard('a.md', 'v1');
			await settle();
			state.log.length = 0;
			state.disk = disk;
			changes.heard('a.md', hash);
			await settle();
			expect(state.log.slice(0, 2)).toEqual(['stop load', 'look']);
			expect(state.log.filter((step) => !['look', 'stop load'].includes(step))).toEqual(log);
			expect(state.notice).toEqual(notice);
		});

		it('it still discards what the user does not want', async () => {
			const { state, changes } = setup({ unsaved: true });
			void changes.reload(true);
			expect(changes.isLocked('a.md')).toBe(true);
			state.disk = 'v2';
			changes.heard('a.md', 'v2');
			await settle();
			expect(state.log).toEqual(['discard and load', 'stop load', 'look', 'discard and load']);
			expect(changes.isLocked('a.md')).toBe(true);
			state.disk = GONE;
			changes.heard('a.md');
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
			expect(changes.isLocked('a.md')).toBe(false);
		});
	});

	describe('while a note is opened', () => {
		function opening() {
			const test = setup();
			const { note } = test.open;
			test.open.note = null;
			test.changes.reset();
			const end = async () => {
				test.open.note = note;
				test.changes.opened();
				await settle();
			};
			return { ...test, end };
		}

		it.each([
			['its deletion', (changes: DiskChanges<WatchedNote>) => changes.heard('a.md')],
			['a list without it', (changes: DiskChanges<WatchedNote>) => changes.listed(['b.md'])]
		])('it does not miss %s', async (_what, hear) => {
			const { state, changes, end } = opening();
			state.disk = GONE;
			hear(changes);
			await end();
			expect(state.notice).toEqual({ kind: 'gone' });
		});

		it('it does not look for what concerns others', async () => {
			const { state, changes, end } = opening();
			changes.heard('b.md');
			changes.listed(['a.md']);
			await end();
			expect(state.log).toEqual([]);
		});
	});

	it('does not replace what a look has shown meanwhile', async () => {
		const { state, open, changes } = setup({ unsaved: true });
		changes.saveFailed(new ApiError('conflict', 409));
		const end = changes.keepMine();
		changes.gone();
		await end;
		expect(open.note?.replace).not.toHaveBeenCalled();
		expect(state.notice).toEqual({ kind: 'gone' });
	});

	describe('while this window moves the note', () => {
		const isMoved = (path: string) => path === 'a.md';

		it('says nothing, however long it takes', async () => {
			const { state, open, changes, newNote } = setup();
			state.disk = GONE;
			const end = changes.moving(isMoved);
			expect(changes.isLocked('a.md')).toBe(true);
			changes.heard('a.md');
			changes.listed(['b.md']);
			changes.gone();
			await vi.advanceTimersByTimeAsync(600_000);
			expect(state.notice).toBeNull();
			open.note = newNote('b.md');
			changes.reset();
			end();
			await settle();
			expect(state.notice).toBeNull();
			expect(state.log).toEqual([]);
			expect(changes.isLocked('a.md')).toBe(false);
		});

		it('says it at the end if the note is still open and gone', async () => {
			const { state, changes } = setup();
			state.disk = GONE;
			const end = changes.moving(isMoved);
			changes.heard('a.md');
			end();
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
		});

		it('waits for the last of two moves', async () => {
			const { state, changes } = setup();
			state.disk = GONE;
			const ends = [changes.moving(isMoved), changes.moving(isMoved)];
			changes.heard('a.md');
			ends[0]();
			await settle();
			expect(state.notice).toBeNull();
			ends[1]();
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
		});

		it('still tells about notes that do not move', async () => {
			const { state, open, changes, newNote } = setup();
			changes.moving(isMoved);
			open.note = newNote('b.md');
			state.disk = GONE;
			changes.heard('b.md');
			await settle();
			expect(state.notice).toEqual({ kind: 'gone' });
		});
	});
});
