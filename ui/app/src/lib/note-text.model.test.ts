import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ApiError } from './api/core.ts';
import type { NoteDetail } from './api/notes.ts';
import { KeptTexts, type KeptText } from './kept-texts.ts';
import { NoteTexts, type NoteText } from './note-text.ts';
import type { SaveOptions, SaveResult } from './save-queue.ts';

/**
 * One note in one or two windows that do things in a random order, with each answer held back for a random time. Nothing that somebody
 * typed may be lost. Each text goes on from the one before it, so a text is still there if one that starts with it is. A page can also end
 * between two changes of the storage.
 */

const SEEDS = 1600;
const STEPS = 30;
const ENTRY = 'notesmith:kept:';

/** The same numbers for the same seed (mulberry32). */
function numbers(seed: number) {
	let state = seed;
	return (below: number): number => {
		state = (state + 0x6d2b79f5) | 0;
		let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
		mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
		return ((mixed ^ (mixed >>> 14)) >>> 0) % below;
	};
}

interface Held {
	page: Page;
	what: string;
	/** What it does with the note, and then its answer. */
	answer: () => void;
}

interface Page {
	isGone: boolean;
	/** What it sees of the storage. Windows are processes of their own, so this can be a moment behind. */
	seen: Map<string, string>;
	kept: KeptTexts;
	texts: NoteTexts;
	/** The open note, and what its editor shows. */
	note: NoteText | null;
	shown: string;
	/** Which opening of the note is the last one. An answer to an older one does nothing. */
	opening: number;
	isOpening: boolean;
	/** After so many changes of the storage the page ends. */
	changesLeft: number;
}

class Model {
	readonly log: string[] = [];
	readonly pages: Page[] = [];
	private readonly random: (below: number) => number;
	private readonly entries = new Map<string, string>();
	private readonly held: Held[] = [];
	private readonly note = { body: 'start', version: 0 };
	/** All that the note ever was. */
	private readonly saved = new Set(['start']);
	private readonly discarded = new Set<string>();
	private readonly typed = new Set<string>();
	private readonly stored = new Set<string>();
	/** What each entry that was ever stored goes on from, by its key. */
	private readonly goesOnFrom = new Map<string, string>();
	/** Settled once the page with this id is gone. */
	private readonly ended = new Map<string, PromiseWithResolvers<void>>();
	/** How much the storage takes. */
	private limit = Infinity;
	private refuse: number | null = null;
	private count = 0;
	private turn = 0;

	constructor(seed: number) {
		this.random = numbers(seed);
		for (let window = 0; window < (seed % 4 === 0 ? 1 : 2); window += 1) this.pages.push(this.newPage());
		// Often a text already waits for the user, which each window can go on with.
		if (this.random(3) === 0) return;
		const { kept } = this.pages[0];
		const id = kept.put({ vault: 'v', path: 'a.md', text: 'start.0', isExact: true, hash: 'v0' });
		kept.fail(id, { kind: 'other', message: '' });
		for (const page of this.pages) this.seeAll(page);
	}

	private newPage(): Page {
		const { entries } = this;
		const isLive = () => {
			// A page that ends while a full storage has neither the old nor the new text loses it. That is known.
			if (this.limit === Infinity && (page.changesLeft -= 1) < 0) page.isGone = true;
			return !page.isGone;
		};
		const kept = new KeptTexts({
			get length() {
				return page.seen.size;
			},
			key: (index) => [...page.seen.keys()][index] ?? null,
			getItem: (key) => page.seen.get(key) ?? null,
			removeItem: (key) => {
				if (!isLive()) return;
				page.seen.delete(key);
				entries.delete(key);
			},
			setItem: (key, value) => {
				if (!isLive()) return;
				if (this.size() + key.length + value.length > this.limit) throw new Error('full');
				page.seen.set(key, value);
				entries.set(key, value);
				if (!key.startsWith(ENTRY)) return;
				const { text, from } = JSON.parse(value);
				this.stored.add(text);
				if (from) this.goesOnFrom.set(key, ENTRY + from);
			}
		});
		const later = <T>(what: string, work: () => T) => this.hold(page, what, work);
		const texts = new NoteTexts({
			kept,
			getNote: () => later('read', () => this.read()),
			queue: {
				hasQueued: async () => false,
				forget: () => later('forget', () => {}),
				save: (_vault, path, text, options = {}) =>
					later(`save ${text}`, () => this.save(page, path, text, options))
			}
		});
		this.ended.set(kept.page, Promise.withResolvers());
		const page: Page = { isGone: false, seen: new Map(entries), kept, texts, note: null, shown: '', opening: 0, isOpening: false, changesLeft: Infinity };
		return page;
	}

	private size(): number {
		return [...this.entries].reduce((sum, [key, value]) => sum + key.length + value.length, 0);
	}

	private seeAll(page: Page) {
		page.seen = new Map(this.entries);
	}

	private hold<T>(page: Page, what: string, work: () => T): Promise<T> {
		return new Promise((resolve, reject) => {
			if (page.isGone) return;
			const answer = () => {
				// A request of a page that is gone still arrives, but nobody hears of it.
				try {
					const result = work();
					if (!page.isGone) resolve(result);
				} catch (error) {
					if (!page.isGone) reject(error);
				}
			};
			this.held.push({ page, what, answer });
		});
	}

	private read(): NoteDetail {
		const { body, version } = this.note;
		return { path: 'a.md', body, frontmatter: null, hash: `v${version}` };
	}

	private write(text: string, expected?: string): string {
		if (this.refuse) throw new ApiError('refused', this.refuse);
		if (expected && expected !== `v${this.note.version}`) throw new ApiError('conflict', 409);
		this.note.body = text;
		this.note.version += 1;
		this.saved.add(text);
		return `v${this.note.version}`;
	}

	private save(page: Page, path: string, text: string, options: SaveOptions): SaveResult {
		if (this.random(4) > 0) return { path, hash: this.write(text, options.expectedHash ?? undefined) };
		// The queue has it now, and sends it at some other time.
		void this.hold(page, `send ${text}`, () => this.write(text, options.expectedHash ?? undefined)).then(
			(hash) => options.later?.onSent(hash),
			(error) => options.later?.onGivenUp?.(error)
		);
		return { path, hash: options.fallbackHash ?? '', queued: true };
	}

	/** As the editor does it. */
	private async open(page: Page) {
		page.note?.leave();
		page.note = null;
		page.isOpening = true;
		const opening = (page.opening += 1);
		const isLast = () => page.opening === opening && !page.isGone;
		await page.texts.settled('v', () => true);
		const note = await page.texts.deps.getNote('v', 'a.md');
		if (!isLast()) return;
		const back = await page.texts.takeBack('v', 'a.md', note);
		if (!isLast()) return;
		page.isOpening = false;
		page.note = page.texts.openNote('v', 'a.md', note.hash, {}, back ?? undefined);
		page.shown = back?.text ?? note.body;
		if (back) page.note.changed(back.text);
		if (back) page.note.keep();
	}

	private close(page: Page) {
		page.isOpening = false;
		page.opening += 1;
		void page.note?.leave();
		page.note = null;
	}

	private reload(page: Page) {
		// Else the user is warned, and stays.
		if (page.texts.keepAll() && !page.isGone) this.replace(page);
	}

	/** The page is gone, and the app starts again in its window. */
	private replace(page: Page) {
		page.isGone = true;
		// Until others hear that it is gone, they see all that it wrote.
		for (const other of this.pages) this.seeAll(other);
		const next = this.newPage();
		this.pages[this.pages.indexOf(page)] = next;
		this.ended.get(page.kept.page)!.resolve();
		next.texts.saveLeftBehind((id) => this.ended.get(id)!.promise);
		void this.open(next);
	}

	private discard(text: string) {
		this.discarded.add(text);
	}

	private pick<T>(from: T[]): T | undefined {
		return from[this.random(from.length || 1)];
	}

	private failedOf(page: Page): KeptText | undefined {
		page.kept.refresh();
		return this.pick(page.kept.all().filter(({ failed }) => failed));
	}

	private readonly steps: [number, string, (page: Page) => unknown][] = [
		[
			16,
			'type',
			(page) => {
				if (!page.note) return page.isOpening ? this.answer(page) : this.open(page);
				page.shown += `.${(this.count += 1)}`;
				this.typed.add(page.shown);
				page.note.changed(page.shown);
			}
		],
		[20, 'answer', (page) => this.answer(page)],
		[12, 'wait', () => vi.advanceTimersByTime(this.pick([50, 250, 250, 6000]) ?? 0)],
		[3, 'save', (page) => page.note?.flush().catch(() => {})],
		[3, 'open', (page) => this.open(page)],
		[1, 'close', (page) => this.close(page)],
		[1, 'reload', (page) => this.reload(page)],
		[1, 'crash soon', (page) => (page.changesLeft = this.random(8))],
		[
			10,
			'save again',
			(page) => {
				const text = this.failedOf(page);
				return text && page.texts.saveKept(text, this.random(3) === 0);
			}
		],
		[1, 'save all failed', (page) => page.texts.saveFailed()],
		[
			1,
			'discard kept',
			(page) => {
				const text = this.failedOf(page);
				if (!text) return;
				// The user is asked, and other windows do not wait for that.
				this.discard(text.text);
				return page.texts.discardKept(text);
			}
		],
		[
			1,
			'discard',
			(page) => {
				if (!page.note) return;
				this.discard(page.shown);
				page.note.discard();
				page.note = null;
			}
		],
		[1, 'refuse', () => (this.refuse = this.pick([403, 422, 503]) ?? null)],
		[2, 'accept', () => (this.refuse = null)],
		[1, 'full', () => (this.limit = this.limit === Infinity ? this.size() : Infinity)],
		[1, 'others', () => this.refuse ?? this.write(`other${(this.count += 1)}`)]
	];

	/** Mostly one of this page, so that the others wait for long. */
	private answer(page?: Page): boolean {
		const own = page && this.random(8) > 0 ? this.held.filter((held) => held.page === page) : this.held;
		const held = this.pick(own);
		if (held) this.held.splice(this.held.indexOf(held), 1);
		if (held) this.log.push(`  ${held.what}`);
		held?.answer();
		return held !== undefined;
	}

	async step() {
		let at = this.random(this.steps.reduce((sum, [weight]) => sum + weight, 0));
		const [, name, run] = this.steps.find(([weight]) => (at -= weight) < 0)!;
		// A window does a few things in a row, while the other one waits for an answer.
		if (this.random(5) === 0) this.turn = this.random(this.pages.length);
		const page = this.pages[this.turn];
		for (const window of this.pages) if (this.random(4) > 0) this.seeAll(window);
		this.log.push(`${this.pages.indexOf(page)} ${name}`);
		void run(page);
		await vi.advanceTimersByTimeAsync(0);
		this.startAgain();
		this.look();
	}

	private startAgain() {
		for (const page of this.pages.filter(({ isGone }) => isGone)) {
			this.log.push(`${this.pages.indexOf(page)} ended`);
			// What was typed since it was written down last is lost.
			const { safe, here } = this.places(this.pages.filter(({ isGone }) => !isGone));
			for (const text of this.lostFrom(this.typed, [...safe, ...here])) this.typed.delete(text);
			this.replace(page);
		}
	}

	/** All answers come, and nobody does anything any more. */
	async end() {
		this.log.push('end');
		this.refuse = null;
		this.limit = Infinity;
		for (const page of this.pages) page.changesLeft = Infinity;
		for (const page of this.pages) this.close(page);
		for (let round = 0; round < 200; round += 1) {
			for (const page of this.pages) this.seeAll(page);
			await vi.advanceTimersByTimeAsync(100);
			if (!this.answer() && round > 100) break;
			await vi.advanceTimersByTimeAsync(0);
			this.look();
		}
		expect(this.held).toEqual([]);
		// What is left is shown to the user in some window, and does not wait for a page that is gone.
		const left = this.pages.flatMap(({ kept }) => kept.all());
		const shown = left.filter(({ failed }) => failed).map(({ text }) => text);
		const unseen = this.lostFrom(left.map(({ text }) => text), shown);
		expect(unseen, this.log.join('\n')).toEqual([]);
	}

	private lostFrom(texts: Iterable<string>, places: string[]): string[] {
		const isIn = (text: string) => places.some((place) => place === text || place.startsWith(`${text}.`));
		return [...texts].filter((text) => !isIn(text));
	}

	private places(pages: Page[]) {
		const entries = [...this.entries].filter(([key]) => key.startsWith(ENTRY));
		const safe = [...entries.map(([, entry]): string => JSON.parse(entry).text), ...this.saved, ...this.discarded];
		const here = pages.flatMap(({ kept, note, shown }) => [
			...kept.all().map(({ text }) => text),
			...(note ? [shown] : [])
		]);
		return { safe, here };
	}

	private look() {
		const { safe, here } = this.places(this.pages);
		// What was once in the storage has to outlive a crash, also while an editor still shows it.
		const lost = { stored: this.lostFrom(this.stored, safe), typed: this.lostFrom(this.typed, [...safe, ...here]) };
		// A text that another one went on from is never there without one that does.
		const isHidden = (key: string) => [...this.goesOnFrom].some(([next, from]) => from === key && this.entries.has(next));
		const back = [...new Set(this.goesOnFrom.values())].filter((key) => this.entries.has(key) && !isHidden(key));
		expect({ ...lost, back }, this.log.join('\n')).toEqual({ stored: [], typed: [], back: [] });
	}
}

describe('the texts of a note in one or two windows, in random orders', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	it.each(Array.from({ length: SEEDS / 200 }, (_, index) => index * 200))('loses no text, from seed %i on', async (first) => {
		for (let seed = first; seed < first + 200; seed += 1) {
			const model = new Model(seed);
			model.log.push(`seed ${seed}`);
			for (let step = 0; step < STEPS; step += 1) await model.step();
			await model.end();
		}
	}, 30_000);
});
