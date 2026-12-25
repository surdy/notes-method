import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ApiError } from './api/core.ts';
import type { NoteDetail } from './api/notes.ts';
import { KeptTexts } from './kept-texts.ts';
import { NoteTexts } from './note-text.ts';
import type { SaveOptions, SaveResult } from './save-queue.ts';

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
