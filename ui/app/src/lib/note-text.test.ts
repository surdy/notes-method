import { get } from 'svelte/store';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ApiError } from './api/core.ts';
import type { NoteDetail } from './api/notes.ts';
import { KeptTexts } from './kept-texts.ts';
import { NoteTexts } from './note-text.ts';
import { SaveQueue, type SaveOptions, type SaveResult } from './save-queue.ts';

function memoryStorage(entries = new Map<string, string>(), isFull = () => false) {
	return {
		get length() {
			return entries.size;
		},
		key: (index: number) => [...entries.keys()][index] ?? null,
		getItem: (key: string) => entries.get(key) ?? null,
		removeItem: (key: string) => void entries.delete(key),
		setItem: (key: string, value: string) => {
			if (isFull()) throw new Error('full');
			entries.set(key, value);
		}
	};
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
	const page = () => {
		const kept = new KeptTexts(memoryStorage(entries, () => state.isFull));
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
	return { server, state, sent, forgotten, page, failed, hold, ...page() };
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
		kept.remove(text.id);
		// An older app did not say it, and a new try to save the text does not make it exact.
		kept.put({ id: 'older', vault: 'v', path: 'a.md', text: 'mine', hash: 'v0' });
		await texts.saveKept('older');
		expect(kept.all()).toMatchObject([{ id: 'older', isExact: false }]);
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

	it('does not take the place of a newer one of another window when its save has to wait', async () => {
		const { texts, kept, state, page, hold } = setup();
		state.refuse = 403;
		const first = texts.openNote('v', 'a.md', 'v0');
		first.changed('older');
		await first.leave();
		expect(kept.all()).toMatchObject([{ text: 'older', failed: { kind: 'other' } }]);

		// The other window shows it too, and tries again, while this one goes on with it.
		state.refuse = null;
		state.queue = true;
		const other = page();
		const release = hold();
		const again = other.texts.saveKept(first.id);
		await vi.advanceTimersByTimeAsync(0);
		const next = texts.openNote('v', 'a.md', 'v0', {}, first.id);
		next.changed('newer');
		next.keep();
		release();
		await again;
		expect(kept.all()).toMatchObject([{ id: first.id, text: 'newer' }]);
	});

	it.each([
		['saved', undefined],
		['refused', new ApiError('refused', 403)]
	])('does not take away a newer one of another window when it is %s later', async (_, error) => {
		const { texts, kept, sent, state, page } = setup();
		state.queue = true;
		const first = texts.openNote('v', 'a.md', 'v0');
		first.changed('older');
		await first.leave();
		const { later } = sent[0].options;
		page().kept.put({ id: first.id, vault: 'v', path: 'a.md', text: 'newer', hash: 'v0' });
		if (error) later?.onGivenUp?.(error);
		else later?.onSent('v1');
		expect(kept.all()).toMatchObject([{ id: first.id, text: 'newer' }]);
		expect(kept.all()[0].failed).toBeUndefined();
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
		expect(await texts.saveKept(kept.all()[0].id)).toBe(true);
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
		expect(await texts.saveKept(id)).toBe(false);
		await texts.saveFailed();
		expect(server.body).toBe('theirs');
		expect(failed(kept)).toEqual(['mine: changed']);
		expect(await texts.saveKept(id, true)).toBe(true);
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
		const { id } = kept.all()[0];
		const saved = texts.saveKept(id);
		texts.openNote('v', 'a.md', 'v0', {}, id);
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
			const again = answer.texts.openNote('v', 'a.md', 'v0', {}, back?.id);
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
		kept.put({ id: 'other', vault: 'v', path: 'a.md', text: 'other', hash: 'v0' });
		await queue.save('v', 'a.md', 'other', { expectedHash: 'v0' });
		await texts.discardKept(text.id);
		expect(kept.all().map(({ id }) => id)).toEqual(['other']);
		expect(await queue.hasQueued('v', isA)).toBe(true);
		expect(get(queue.saveState)).toBe('failed-retrying');

		await texts.discardKept('other');
		expect(await queue.hasQueued('v', isA)).toBe(false);
		// Nothing is left that a click on "retry" could send.
		expect(get(queue.saveState)).toBe('idle');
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
