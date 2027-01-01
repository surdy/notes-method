import { get } from 'svelte/store';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ApiError } from './api/core.ts';
import type { NoteDetail } from './api/notes.ts';
import { KeptTexts } from './kept-texts.ts';
import { NoteTexts } from './note-text.ts';
import { SaveQueue, type SaveOptions, type SaveResult } from './save-queue.ts';

/** `seen` is what this window sees of the entries, which can be a moment behind. */
function memoryStorage(entries = new Map<string, string>(), isFull = () => false, seen = entries) {
	const size = () => [...entries].reduce((sum, [key, value]) => sum + key.length + value.length, 0);
	/** While it is full, it takes as much as it had when it became full. */
	let limit: number | null = null;
	return {
		get length() {
			return seen.size;
		},
		key: (index: number) => [...seen.keys()][index] ?? null,
		getItem: (key: string) => seen.get(key) ?? null,
		removeItem: (key: string) => {
			seen.delete(key);
			entries.delete(key);
		},
		setItem: (key: string, value: string) => {
			limit = isFull() ? (limit ?? size()) : null;
			const before = entries.has(key) ? key.length + entries.get(key)!.length : 0;
			if (limit !== null && size() - before + key.length + value.length > limit) throw new Error('full');
			seen.set(key, value);
			entries.set(key, value);
		}
	};
}

function storedTexts(entries: Map<string, string>): string[] {
	const keys = [...entries.keys()].filter((key) => key.startsWith('notesmith:kept:'));
	return keys.map((key) => JSON.parse(entries.get(key)!).text);
}

/** Pages of one browser, with a daemon that has one note. */
function setup() {
	const server = { body: 'old', version: 0, isGone: false };
	const entries = new Map<string, string>();
	const state = { isFull: false, refuse: null as number | null, queue: false };
	const sent: { text: string; options: SaveOptions }[] = [];
	const holds: Promise<void>[] = [];
	const forgotten: string[] = [];
	const note = (): NoteDetail => ({
		path: 'a.md',
		body: server.body,
		frontmatter: null,
		hash: `v${server.version}`
	});
	const page = (seen = entries) => {
		const kept = new KeptTexts(memoryStorage(entries, () => state.isFull, seen));
		const texts = new NoteTexts({
			kept,
			getNote: async () => {
				if (server.isGone) throw new ApiError('gone', 404);
				return note();
			},
			queue: {
				hasQueued: async () => false,
				forget: async (_vault, path) => void forgotten.push(path),
				save: async (_vault, path, text, options = {}): Promise<SaveResult> => {
					sent.push({ text, options });
					await holds.shift();
					if (state.queue) return { path, hash: options.fallbackHash ?? '', queued: true };
					if (state.refuse) throw new ApiError('refused', state.refuse);
					if (options.expectedHash && options.expectedHash !== note().hash) {
						throw new ApiError('conflict', 409);
					}
					server.body = text;
					server.version += 1;
					return { path, hash: note().hash };
				}
			}
		});
		return { kept, texts };
	};
	const failed = (kept: KeptTexts) => {
		kept.refresh();
		return kept.all().map(({ text, failed }) => `${text}: ${failed?.kind ?? 'waiting'}`);
	};
	const hold = () => {
		let release = () => {};
		holds.push(new Promise((resolve) => (release = resolve)));
		return () => release();
	};
	return { server, state, entries, sent, forgotten, page, failed, hold, ...page() };
}

const isA = (path: string) => path === 'a.md';

describe('the text of a note', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	it('is saved when the note is left at once', async () => {
		const { texts, kept, server } = setup();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		void text.leave();
		expect(kept.all()).toHaveLength(1);
		await texts.settled('v', isA);
		expect(server.body).toBe('new');
		expect(kept.all()).toEqual([]);
	});

	it('says with a kept text whether it has the line endings of the file', async () => {
		const { texts, kept, sent, state } = setup();
		state.refuse = 403;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.leave();
		expect(kept.all()).toMatchObject([{ text: 'new', isExact: true }]);
		kept.remove(text.id!);
		// An older app did not say it, and a new try to save the text does not make it exact.
		await texts.saveKept({ id: kept.put({ vault: 'v', path: 'a.md', text: 'mine', hash: 'v0' }) });
		expect(kept.all().map(({ text, isExact }) => [text, isExact ?? false])).toEqual([['mine', false]]);
		expect(sent.map(({ options }) => options.isExact)).toEqual([true, false]);
	});

	it('is kept with its last change if it goes to the queue before that was written down', async () => {
		const { texts, kept, state } = setup();
		state.queue = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('ne');
		await vi.advanceTimersByTimeAsync(200);
		text.changed('new');
		await text.flush();
		expect(kept.all()).toMatchObject([{ text: 'new' }]);
		await vi.advanceTimersByTimeAsync(200);
		expect(kept.all()).toMatchObject([{ text: 'new' }]);
	});

	it('is not sent again when nothing changed', async () => {
		const { texts, sent } = setup();
		await texts.openNote('v', 'a.md', 'v0').leave();
		expect(sent).toEqual([]);
	});

	it('is sent after the save that runs, and expects what that one wrote', async () => {
		const { texts, server, sent, hold } = setup();
		const release = hold();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('one');
		void text.flush();
		await vi.advanceTimersByTimeAsync(0);
		text.changed('two');
		void text.leave();
		let isSettled = false;
		const settled = texts.settled('v', isA).then(() => (isSettled = true));
		await vi.advanceTimersByTimeAsync(0);
		expect(isSettled).toBe(false);
		release();
		await settled;
		expect(sent.map(({ options }) => options.expectedHash)).toEqual(['v0', 'v1']);
		expect(server.body).toBe('two');
	});

	it.each([
		[409, 'changed'],
		[422, 'other']
	])('is kept when a left note answers %i', async (status, kind) => {
		const { texts, kept, state, failed } = setup();
		state.refuse = status;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.leave();
		expect(failed(kept)).toEqual([`new: ${kind}`]);
		expect(await texts.hasUnsaved('v', isA)).toBe(true);

		state.refuse = null;
		expect(await texts.saveKept(kept.all()[0])).toBe(true);
		expect(kept.all()).toEqual([]);
	});

	it('is saved over another text only when the user says so', async () => {
		const { texts, kept, server, failed } = setup();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('mine');
		server.body = 'theirs';
		server.version = 7;
		await text.leave();
		const { id } = kept.all()[0];
		expect(await texts.saveKept(kept.get(id)!)).toBe(false);
		await texts.saveFailed();
		expect(server.body).toBe('theirs');
		expect(failed(kept)).toEqual(['mine: changed']);
		expect(await texts.saveKept(kept.get(id)!, true)).toBe(true);
		expect(server.body).toBe('mine');
	});

	it('is unsaved again when the queue does not send it any more', async () => {
		const { texts, state, server, sent } = setup();
		state.queue = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.flush();
		expect(text.isUnsaved()).toBe(false);
		sent[0].options.later?.onGivenUp?.(new ApiError('conflict', 409));
		expect(text.isUnsaved()).toBe(true);
		state.queue = false;
		await text.flush();
		expect(text.isUnsaved()).toBe(false);
		expect(server.body).toBe('new');
	});

	it('is written down while the user types, and not only when the page goes', async () => {
		const { texts, kept } = setup();
		texts.openNote('v', 'a.md', 'v0').changed('new');
		await vi.advanceTimersByTimeAsync(200);
		expect(kept.all().map(({ text }) => text)).toEqual(['new']);
		await vi.advanceTimersByTimeAsync(800);
		expect(kept.all()).toEqual([]);
	});

	it('stays kept while the queue has it', async () => {
		const { texts, kept, state, sent, failed } = setup();
		state.queue = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.leave();
		expect(failed(kept)).toEqual(['new: waiting']);
		sent[0].options.later?.onGivenUp?.(new ApiError('down', 503));
		expect(failed(kept)).toEqual(['new: other']);
		sent[0].options.later?.onSent('v1');
		expect(kept.all()).toEqual([]);
	});

	it('is shown when the note is left after the queue gave up', async () => {
		const { texts, kept, state, sent, failed } = setup();
		state.queue = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.flush();
		sent[0].options.later?.onGivenUp?.(new ApiError('down', 503));
		expect(failed(kept)).toEqual(['new: waiting']);
		await text.leave();
		expect(failed(kept)).toEqual(['new: other']);
	});

	it('is gone only when the user discards it', async () => {
		const { texts, kept, sent } = setup();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		text.keep();
		text.discard();
		await texts.settled('v', isA);
		await vi.advanceTimersByTimeAsync(5000);
		expect(kept.all()).toEqual([]);
		expect(sent).toEqual([]);
	});

	it('comes back into the editor if it was made from what is opened', async () => {
		const { texts, kept, state, page, forgotten } = setup();
		state.refuse = 422;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.leave();
		const now = { path: 'a.md', body: 'old', frontmatter: null, hash: 'v0' };
		expect((await texts.takeBack('v', 'a.md', now))?.text).toBe('new');
		expect(forgotten).toEqual(['a.md']);
		expect(await texts.takeBack('v', 'b.md', now)).toBeNull();
		// Another window has it still open.
		expect(await page().texts.takeBack('v', 'a.md', now)).toBeNull();
		expect(await texts.takeBack('v', 'a.md', { ...now, body: 'x', hash: 'v5' })).toBeNull();
		expect(kept.all()).toHaveLength(1);
	});

	it('is saved by the next page, once the one before is gone', async () => {
		const { texts, server, page } = setup();
		texts.openNote('v', 'a.md', 'v0').changed('new');
		expect(texts.keepAll()).toBe(true);
		const next = page();
		let go = () => {};
		next.texts.saveLeftBehind(() => new Promise((resolve) => (go = resolve)));
		await vi.advanceTimersByTimeAsync(500);
		expect(server.body).toBe('old');
		go();
		await vi.advanceTimersByTimeAsync(0);
		expect(server.body).toBe('new');
		expect(next.kept.all()).toEqual([]);
	});

	it('is saved by the next page also if an older text was on its way', async () => {
		const { texts, server, page, hold } = setup();
		const text = texts.openNote('v', 'a.md', 'v0');
		hold();
		text.changed('one');
		void text.flush();
		await vi.advanceTimersByTimeAsync(0);
		text.changed('two');
		texts.keepAll();
		server.body = 'one';
		server.version = 1;
		const next = page();
		next.texts.saveLeftBehind(async () => {});
		await next.texts.settled('v', isA);
		expect(server.body).toBe('two');
	});

	it('stays kept while a newer one waits for the save that runs', async () => {
		const { texts, kept, server, hold } = setup();
		const release = hold();
		const next = hold();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('one');
		void text.flush();
		await vi.advanceTimersByTimeAsync(0);
		text.changed('two');
		release();
		await vi.advanceTimersByTimeAsync(0);
		expect(server.body).toBe('one');
		expect(kept.all()).toMatchObject([{ text: 'two', hash: 'v1' }]);
		next();
		await text.leave();
		expect(server.body).toBe('two');
	});

	it('is not written down again once it is saved', async () => {
		const { texts, kept } = setup();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.flush();
		texts.keepAll();
		expect(kept.all()).toEqual([]);
	});

	it('is not sent again on its own when the note was changed elsewhere', async () => {
		const { texts, kept, state, server, sent, failed } = setup();
		state.refuse = 409;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('mine');
		await text.leave();
		// Also if the note is as it was: the user was asked, and did not answer yet.
		state.refuse = null;
		sent.length = 0;
		await texts.saveFailed();
		expect(sent).toEqual([]);
		expect(server.body).toBe('old');
		expect(failed(kept)).toEqual(['mine: changed']);
	});

	it('is left to the editor that opens it while it is about to be saved', async () => {
		const { texts, kept, state, sent } = setup();
		state.refuse = 422;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.leave();
		state.refuse = null;
		sent.length = 0;
		const [back] = kept.all();
		const { id } = back;
		const saved = texts.saveKept(back);
		texts.openNote('v', 'a.md', 'v0', {}, back);
		expect(await saved).toBe(false);
		expect(sent).toEqual([]);
		expect(kept.get(id)?.text).toBe('new');
	});

	it('is dropped when the note is opened and has it already', async () => {
		const { texts, kept, state } = setup();
		state.refuse = 422;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.leave();
		const now = { path: 'a.md', body: 'new', frontmatter: null, hash: 'v0' };
		expect(await texts.takeBack('v', 'a.md', now)).toBeNull();
		expect(kept.all()).toEqual([]);
	});

	it('replaces the version that the user was told about, and no later one', async () => {
		const { texts, kept, state, server, page, failed } = setup();
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('mine');
		text.keep();
		Object.assign(server, { body: 'theirs', version: 1 });
		state.queue = true;
		text.replace('v1');
		await text.flush();
		expect(kept.all()).toMatchObject([{ text: 'mine', hash: 'v1' }]);

		// The page is closed, and the note changes once more.
		state.queue = false;
		Object.assign(server, { body: 'theirs again', version: 2 });
		const next = page();
		next.texts.saveLeftBehind(async () => {});
		await next.texts.settled('v', isA);
		expect(server.body).toBe('theirs again');
		expect(failed(next.kept)).toEqual(['mine: changed']);
	});

	describe('when a save gets no answer', () => {
		async function leaveWithout(answer = setup()) {
			const release = answer.hold();
			const text = answer.texts.openNote('v', 'a.md', 'v0');
			text.changed('one');
			void text.leave();
			const settled = answer.texts.settled('v', isA);
			await vi.advanceTimersByTimeAsync(5000);
			expect(await settled).toBe(false);
			const now = { path: 'a.md', body: 'old', frontmatter: null, hash: 'v0' };
			const back = await answer.texts.takeBack('v', 'a.md', now);
			expect(back?.text).toBe('one');
			const again = answer.texts.openNote('v', 'a.md', 'v0', {}, back ?? undefined);
			again.changed('one two');
			again.keep();
			return { ...answer, release, again };
		}

		it('opens the note with it, and goes on from a late answer', async () => {
			const { release, again, server, kept } = await leaveWithout();
			release();
			await vi.advanceTimersByTimeAsync(0);
			expect(server.body).toBe('one');
			expect(kept.all()).toMatchObject([{ text: 'one two', hash: 'v1' }]);
			await again.leave();
			expect(server.body).toBe('one two');
			expect(kept.all()).toEqual([]);
		});

		it('does not queue the older text when it fails in the end', async () => {
			const { release, state, sent, kept, failed } = await leaveWithout();
			expect(sent[0].options.isWanted?.()).toBe(false);
			state.refuse = 422;
			release();
			await vi.advanceTimersByTimeAsync(0);
			expect(failed(kept)).toEqual(['one two: waiting']);
		});

		it('can still change the note, also if the text was discarded', async () => {
			const { texts, kept, hold } = setup();
			hold();
			const text = texts.openNote('v', 'a.md', 'v0');
			text.changed('one');
			void text.flush();
			await vi.advanceTimersByTimeAsync(0);
			text.discard();
			expect(kept.all()).toEqual([]);
			const unsaved = texts.hasUnsaved('v', isA);
			await vi.advanceTimersByTimeAsync(5000);
			expect(await unsaved).toBe(true);
		});

		it('counts as unsaved', async () => {
			const { texts, hold } = setup();
			hold();
			const text = texts.openNote('v', 'a.md', 'v0');
			text.changed('one');
			void text.leave();
			const unsaved = texts.hasUnsaved('v', isA);
			await vi.advanceTimersByTimeAsync(5000);
			expect(await unsaved).toBe(true);
		});
	});

	describe('when the note has another version than expected', () => {
		/** The first text is sent and arrives, but nobody hears of it. */
		async function loseAnswer() {
			const answer = setup();
			const { texts, state, server } = answer;
			const givenUp: unknown[] = [];
			const text = texts.openNote('v', 'a.md', 'v0', { onGivenUp: (e) => givenUp.push(e) });
			state.queue = true;
			text.changed('one');
			await text.flush();
			state.queue = false;
			Object.assign(server, { body: 'one\n', version: 1 });
			return { ...answer, text, givenUp };
		}

		it('goes on from its own late text', async () => {
			const { text, server, sent, kept } = await loseAnswer();
			text.changed('one two');
			await text.flush();
			expect(sent.map(({ options }) => options.expectedHash)).toEqual(['v0', 'v0', 'v1']);
			expect(server.body).toBe('one two');
			expect(kept.all()).toEqual([]);
		});

		it('goes on from it also if the queue is refused', async () => {
			const { text, texts, state, server, sent, kept, givenUp } = await loseAnswer();
			state.queue = true;
			text.changed('one two');
			await text.flush();
			await text.leave();
			state.queue = false;
			sent[1].options.later?.onGivenUp?.(new ApiError('conflict', 409));
			await vi.advanceTimersByTimeAsync(0);
			await texts.settled('v', isA);
			expect(server.body).toBe('one two');
			expect(givenUp).toEqual([]);
			expect(kept.all()).toEqual([]);
		});

		it('does not go back when the first answer comes last', async () => {
			const { text, server, sent, kept } = await loseAnswer();
			text.changed('one two');
			await text.flush();
			sent[0].options.later?.onSent('v1');
			expect(text.hash).toBe('v2');
			text.changed('one two three');
			await text.flush();
			expect(server.body).toBe('one two three');
			expect(kept.all()).toEqual([]);
		});

		it('is not alarmed by its own late text', async () => {
			const { text, server } = await loseAnswer();
			expect(await text.changeByOthers()).toBeNull();
			expect(text.hash).toBe('v1');
			expect(server.body).toBe('one\n');
		});

		it('does not replace what others made of its late text', async () => {
			const { text, texts, server, kept, failed } = await loseAnswer();
			Object.assign(server, { body: 'one, and theirs', version: 2 });
			expect(await text.changeByOthers()).toBe('v2');
			text.changed('one two');
			await expect(text.flush()).rejects.toThrow('conflict');
			await text.leave();
			expect(server.body).toBe('one, and theirs');
			expect(failed(kept)).toEqual(['one two: changed']);
			expect(texts.sent.size).toBe(1);
		});

		it('knows that others brought back an older text of its own', async () => {
			const { texts, server } = setup();
			const text = texts.openNote('v', 'a.md', 'v0');
			for (const typed of ['one', 'one two']) {
				text.changed(typed);
				await text.flush();
			}
			Object.assign(server, { body: 'one', version: 3 });
			expect(await text.changeByOthers()).toBe('v3');
			text.changed('one two three');
			await expect(text.flush()).rejects.toThrow('conflict');
			expect(server.body).toBe('one');
		});

		it('is not sent again if nobody can tell what is on the disk', async () => {
			const { text, server, sent } = await loseAnswer();
			server.isGone = true;
			text.changed('one two');
			await expect(text.flush()).rejects.toThrow('conflict');
			expect(sent).toHaveLength(2);
			expect(server.body).toBe('one\n');
		});

		it('does not take a text for sent that was only typed', async () => {
			const { texts, server } = setup();
			const text = texts.openNote('v', 'a.md', 'v0');
			text.changed('one');
			Object.assign(server, { body: 'one', version: 1 });
			expect(await text.changeByOthers()).toBe('v1');
		});

		it('looks again if a save ends while it looks', async () => {
			const { kept, texts: { deps } } = setup();
			const answers = ['v0', 'v1'];
			const texts = new NoteTexts({
				kept,
				queue: deps.queue,
				getNote: async (_vault, path) => {
					const hash = answers.shift() ?? 'none';
					if (hash === 'v0') await new Promise((resolve) => setTimeout(resolve, 100));
					return { path, body: hash, frontmatter: null, hash };
				}
			});
			const text = texts.openNote('v', 'a.md', 'older');
			const look = text.changeByOthers();
			text.hash = 'v1';
			await vi.advanceTimersByTimeAsync(100);
			expect(await look).toBeNull();
		});

		it('is known by the next page if its older text arrived', async () => {
			const { text, texts, server, page } = await loseAnswer();
			text.changed('one two');
			texts.keepAll();
			const next = page();
			next.texts.saveLeftBehind(async () => {});
			await next.texts.settled('v', isA);
			expect(server.body).toBe('one two');
		});
	});

	it('leaves the queue too when its kept copy is discarded', async () => {
		const { kept } = setup();
		const queue = new SaveQueue({
			autoInit: false,
			putNote: async () => {
				throw new ApiError('down', 503);
			},
			schedule: () => 0,
			cancel: () => {}
		});
		const texts = new NoteTexts({ kept, queue });
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('mine');
		await text.leave();
		expect(await queue.hasQueued('v', isA)).toBe(true);

		// What the queue has can also be the text of another window.
		const other = kept.put({ vault: 'v', path: 'a.md', text: 'other', hash: 'v0' });
		await queue.save('v', 'a.md', 'other', { expectedHash: 'v0' });
		await texts.discardKept({ id: text.id! });
		expect(kept.all().map(({ id }) => id)).toEqual([other]);
		expect(await queue.hasQueued('v', isA)).toBe(true);
		expect(get(queue.saveState)).toBe('failed-retrying');

		await texts.discardKept({ id: other });
		expect(await queue.hasQueued('v', isA)).toBe(false);
		// Nothing is left that a click on "retry" could send.
		expect(get(queue.saveState)).toBe('idle');
	});

	/** Another window goes on with the same kept text, at each moment at which this one waits. */
	describe('of which another window has a newer one', () => {
		function shared(failed = true) {
			const all = setup();
			const { kept } = all;
			const id = kept.put({ vault: 'v', path: 'a.md', text: 'older', hash: 'v0' });
			if (failed) kept.fail(id, { kind: 'other', message: '' });
			const shown = kept.get(id)!;
			const other = all.page();
			/** What the other window does when its user types. */
			const typeThere = (page = other) => {
				const text = page.texts.openNote('v', 'a.md', 'v0', {}, shown);
				text.changed('newer');
				text.keep();
			};
			const expectNewer = (...others: string[]) => {
				expect(all.failed(other.kept).sort()).toEqual([...others, 'newer: waiting'].sort());
			};
			return { ...all, other, typeThere, expectNewer, shown };
		}

		it.each(['not saved', 'saved already', 'changed by others', 'gone'])(
			'keeps that while it looks at the note, which is %s',
			async (how) => {
				const { texts, server, sent, typeThere, expectNewer, shown } = shared();
				if (how === 'saved already') server.body = 'older';
				if (how === 'changed by others') Object.assign(server, { body: 'theirs', version: 1 });
				if (how === 'gone') server.isGone = true;
				const saved = texts.saveKept(shown);
				typeThere();
				expect(await saved).toBe(false);
				expect(sent).toEqual([]);
				expectNewer();
			}
		);

		it.each(['older', 'theirs'])('keeps that while the queue forgets it, and the note has %j', async (body) => {
			const { server, kept, typeThere, expectNewer, shown } = shared();
			Object.assign(server, { body, version: 1 });
			const note = { path: 'a.md', body, frontmatter: null, hash: 'v1' };
			const queue = { hasQueued: async () => false, forget: async () => typeThere(), save: async () => expect.unreachable() };
			const texts = new NoteTexts({ kept, queue, getNote: async () => note });
			expect(await texts.saveKept(shown)).toBe(false);
			expectNewer();
		});

		it.each([
			['saved already', 'older', 'v1'],
			['the one that it was made from', 'old', 'v0'],
			['changed by others', 'theirs', 'v1']
		])('does not open the note with it, which is %s', async (_, body, hash) => {
			const { kept, typeThere, expectNewer } = shared(false);
			const queue = { hasQueued: async () => false, forget: async () => typeThere(), save: async () => expect.unreachable() };
			const texts = new NoteTexts({ kept, queue, getNote: async () => expect.unreachable() });
			expect(await texts.takeBack('v', 'a.md', { path: 'a.md', body, frontmatter: null, hash })).toBeNull();
			expectNewer();
		});

		it.each(['saved', 'refused', 'queued'])('keeps that when an answer comes, and it is %s', async (how) => {
			const { texts, state, hold, typeThere, expectNewer, shown } = shared();
			if (how === 'refused') state.refuse = 403;
			state.queue = how === 'queued';
			const release = hold();
			const saved = texts.saveKept(shown);
			await vi.advanceTimersByTimeAsync(0);
			typeThere();
			release();
			// The one here was sent before the other window went on, so it is a text of its own by now.
			expect(await saved).toBe(how === 'saved');
			expectNewer(...({ refused: ['older: other'], queued: ['older: waiting'] }[how] ?? []));
		});

		it.each(['saved', 'refused'])('keeps that when the queue is through, and it is %s', async (how) => {
			const { texts, state, sent, typeThere, expectNewer, shown } = shared();
			state.queue = true;
			await texts.saveKept(shown);
			typeThere();
			const { later } = sent[0].options;
			if (how === 'saved') later?.onSent('v1');
			else later?.onGivenUp?.(new ApiError('refused', 403));
			expectNewer(...(how === 'saved' ? [] : ['older: other']));
		});

		it('keeps both when the user types here as well', async () => {
			const { texts, kept, typeThere, expectNewer, shown } = shared();
			const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
			text.changed('mine');
			typeThere();
			await vi.advanceTimersByTimeAsync(200);
			expectNewer('mine: waiting');
			text.changed('mine too');
			text.keep();
			expectNewer('mine too: waiting');
			expect(kept.get(text.id)?.text).toBe('mine too');
			expect(texts.opened(text.id)).toBe(text);
		});

		it.each(['typed', 'saved again'])('keeps both when this one is %s in the same instant', async (how) => {
			const all = shared();
			const { entries, page, state, typeThere, expectNewer, shown } = all;
			state.queue = true;
			// Windows are processes of their own: each can write before it sees what the other one wrote.
			const [one, two] = [page(new Map(entries)), page(new Map(entries))];
			if (how === 'saved again') {
				const saved = one.texts.saveKept(shown);
				typeThere(two);
				await saved;
				expectNewer('older: waiting');
				return;
			}
			const text = one.texts.openNote('v', 'a.md', 'v0', {}, shown);
			text.changed('mine');
			typeThere(two);
			text.keep();
			expectNewer('mine: waiting');
		});

		it.each(['refused', 'discarded', 'saved already'])('is left alone by what comes late: %s', async (how) => {
			const { page, entries, state, hold, server, kept, failed } = setup();
			state.queue = true;
			const writer = page();
			const text = writer.texts.openNote('v', 'a.md', 'v0');
			text.changed('older');
			text.keep();
			// The other window does not see yet what happens from now on.
			const other = page(new Map(entries));
			const [shown] = other.kept.all();
			state.queue = false;
			if (how === 'refused') state.refuse = 422;
			if (how === 'saved already') server.body = 'older';
			const release = hold();
			if (how !== 'refused') release();
			const late = how === 'discarded' ? () => other.texts.discardKept(shown) : () => other.texts.saveKept(shown);
			const done = how === 'refused' ? late() : null;
			await vi.advanceTimersByTimeAsync(0);
			text.changed('older newer');
			text.keep();
			release();
			await (done ?? late());
			expect(storedTexts(entries)).toContain('older newer');
			expect(failed(kept)).toContain('older newer: waiting');
		});

		it('stays in the storage until that takes the text that goes on from it', async () => {
			const { texts, state, entries, kept, shown, failed } = shared();
			const stored = () => storedTexts(entries);
			const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
			state.isFull = true;
			text.changed('mine');
			text.keep();
			expect(stored()).toEqual(['older']);
			// It is listed once.
			expect(failed(kept)).toEqual(['mine: waiting']);
			state.isFull = false;
			state.refuse = 403;
			await text.leave();
			expect(stored()).toEqual(['mine']);
			expect(failed(kept)).toEqual(['mine: other']);
		});

		it('is gone on with once, also if the storage does not take that', async () => {
			const { texts, state, kept, shown, sent } = shared();
			state.isFull = true;
			state.queue = true;
			const note = { path: 'a.md', body: 'old', frontmatter: null, hash: 'v0' };
			const back = texts.takeBack('v', 'a.md', note);
			const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
			text.changed('mine');
			await text.leave();
			expect((await back)?.text).not.toBe('older');
			expect(await texts.saveKept(shown)).toBe(false);
			expect(await texts.discardKept(shown)).toBe(false);
			kept.fail(shown.id, { kind: 'other', message: '' });
			expect(sent.map(({ text }) => text)).toEqual(['mine']);
			expect(kept.all().map(({ text }) => text)).toEqual(['mine']);
		});

		it.each(['saved', 'discarded'])('is gone when what goes on from it is %s before it was written down', async (how) => {
			const { texts, kept, shown } = shared();
			const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
			text.changed('mine');
			if (how === 'saved') await text.flush();
			else text.discard();
			expect(kept.all()).toEqual([]);
		});

		it('goes on from its own save when the answer comes after that', async () => {
			const { texts, server, hold, typeThere, expectNewer, shown } = shared();
			const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
			const release = hold();
			text.changed('mine');
			const saved = text.flush();
			await vi.advanceTimersByTimeAsync(0);
			typeThere();
			text.changed('mine too');
			text.keep();
			release();
			await saved;
			await text.flush();
			expect(server.body).toBe('mine too');
			expectNewer();
		});

		it.each(['goes on', 'is saved', 'is discarded', 'is refused'])(
			'keeps that when the storage did not take the one here, which %s',
			async (how) => {
				const { texts, state, entries, typeThere, shown } = shared();
				const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
				state.isFull = true;
				text.changed('mine');
				text.keep();
				state.isFull = false;
				typeThere();
				if (how === 'goes on') text.changed('mine too');
				if (how === 'goes on') text.keep();
				if (how === 'is saved') await text.flush();
				if (how === 'is discarded') text.discard();
				if (how === 'is refused') state.refuse = 403;
				if (how === 'is refused') await text.leave();
				const stored = storedTexts(entries);
				const own = { 'goes on': ['mine too'], 'is refused': ['mine'] }[how] ?? [];
				expect(stored).toEqual(['newer', ...own]);
				expect(texts.deps.kept.outliveThisPage()).toBe(true);
			}
		);

		it.each(['saved', 'discarded'])('keeps that when the one here is %s', async (how) => {
			const { texts, typeThere, expectNewer, shown } = shared();
			const text = texts.openNote('v', 'a.md', 'v0', {}, shown);
			text.changed('mine');
			text.keep();
			typeThere();
			if (how === 'saved') await text.flush();
			else text.discard();
			expectNewer();
		});

		it('keeps that while the user is asked about the one that is shown', async () => {
			const { texts, sent, typeThere, expectNewer, shown } = shared();
			typeThere();
			expect(await texts.discardKept(shown)).toBe(false);
			expect(await texts.saveKept(shown, true)).toBe(false);
			expect(sent).toEqual([]);
			expectNewer();
		});

		it('does not bring one back that was discarded there', async () => {
			const { texts, other, state, hold, kept, shown } = shared();
			state.queue = true;
			const release = hold();
			const saved = texts.saveKept(shown);
			await vi.advanceTimersByTimeAsync(0);
			await other.texts.discardKept(kept.all()[0]);
			release();
			await saved;
			expect(kept.all()).toEqual([]);
		});
	});

	it('still waits for the user when an older text arrives after it was refused', async () => {
		const { texts, kept, state, sent, failed } = setup();
		state.queue = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('one');
		await text.flush();
		state.queue = false;
		state.refuse = 403;
		text.changed('one two');
		await text.leave();
		expect(failed(kept)).toEqual(['one two: other']);
		sent[0].options.later?.onSent('v1');
		expect(failed(kept)).toEqual(['one two: other']);
		expect(kept.all()[0].hash).toBe('v1');
	});

	it('is shown when it was given up, and fails again after the note was left', async () => {
		const { texts, kept, state, sent, failed, hold } = setup();
		state.queue = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		await text.flush();
		sent[0].options.later?.onGivenUp?.(new ApiError('refused', 403));
		state.queue = false;
		state.refuse = 403;
		const release = hold();
		const again = expect(text.flush()).rejects.toThrow('refused');
		await vi.advanceTimersByTimeAsync(0);
		void text.leave();
		release();
		await again;
		expect(failed(kept)).toEqual(['new: other']);
	});

	it('belongs to the page that goes on with it, also before something is typed', () => {
		const { texts, kept, page } = setup();
		const text = page().texts.openNote('v', 'a.md', 'v0');
		text.changed('new');
		text.keep();
		const [left] = kept.all();
		const next = texts.openNote('v', 'a.md', 'v0', {}, left);
		next.changed(left.text);
		next.keep();
		expect(left.page).not.toBe(kept.page);
		expect(kept.all()).toMatchObject([{ text: 'new', page: kept.page }]);
		// Nothing changed since, so nothing is written.
		const { id } = next;
		next.keep();
		expect(next.id).toBe(id);
	});

	it('tells when it would go with the page', async () => {
		const { texts, kept, state } = setup();
		state.isFull = true;
		const text = texts.openNote('v', 'a.md', 'v0');
		expect(texts.keepAll()).toBe(true);
		text.changed('new');
		expect(texts.keepAll()).toBe(false);
		await text.leave();
		expect(kept.all()).toEqual([]);
		expect(texts.keepAll()).toBe(true);
	});
});
