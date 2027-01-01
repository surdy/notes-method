import { ApiError } from './api/core.ts';
import { getNote, SAVE_LIMIT_MS, type NoteDetail } from './api/notes.ts';
import { createAutoSave } from './editor/auto-save.ts';
import { CHANGED, failureOf } from './kept-failure.ts';
import { keptTexts, type KeptFrom, type KeptText, type KeptTexts } from './kept-texts.ts';
import { isSavedAs } from './note-source.ts';
import { saveQueue, type SaveQueue } from './save-queue.ts';
import { endsWithin } from './time-limit.ts';

/** Told about the saves of one note, also of those that end after the note was left. */
export interface NoteTextEvents {
	onSaving?: () => void;
	onSaved?: (hash: string) => void;
	onError?: (error: unknown) => void;
	/** The same for a save that the queue sends later. */
	onSentLater?: (hash: string) => void;
	onLaterError?: () => void;
	/** The queue does not send it any more, so it is unsaved again. */
	onGivenUp?: (error: unknown) => void;
}

export interface NoteTextDependencies {
	queue: Pick<SaveQueue, 'save' | 'forget' | 'hasQueued'>;
	kept: KeptTexts;
	getNote: (vault: string, path: string, limitMs?: number) => Promise<NoteDetail>;
}

/** So often a text that changes is written down. */
const KEEP_MS = 200;
/** How long to wait for what a page left that may still be there. */
const LEFT_BEHIND_MS = 500;
/** How long a note that is opened waits for a save of it that still runs. */
const SETTLED_MS = 5_000;
/** How long to look at the note on the disk before the user is told of a change. */
const LOOK_MS = 5_000;
/** So many texts of a note are remembered while no answer says that one of them is saved. */
const MAX_SENT = 20;

/**
 * The texts of notes on their way to the daemon. They belong to their notes and not to what is
 * on the screen: a note can be left at any time, and its last changes are still saved.
 */
export class NoteTexts {
	readonly deps: NoteTextDependencies;
	private readonly open = new Set<NoteText>();
	/** What is still being saved for notes that were left. */
	private readonly ending = new Map<string, Set<Promise<void>>>();
	private leftBehind: Promise<unknown> = Promise.resolve();
	/** Pages that are gone. What they left can be saved from here. */
	private readonly gonePages = new Set<string>();
	pageIsLeaving = false;
	/**
	 * Texts that this page sent, the oldest first, until it hears that one of them or a later one
	 * is saved. Each can be on the disk by now. By the first ids of their texts.
	 */
	readonly sent = new Map<string, string[]>();
	/** The first id of a text that went on under others, by those. */
	readonly firstIds = new Map<string, string>();

	constructor(dependencies: Partial<NoteTextDependencies> = {}) {
		this.deps = {
			queue: saveQueue,
			kept: keptTexts,
			getNote: (vault, path, limitMs = SAVE_LIMIT_MS) => getNote(vault, path, limitMs),
			...dependencies
		};
	}

	/** `from` is the kept text which this one goes on with, and `isExact` that of it. */
	openNote(
		vault: string,
		path: string,
		hash: string,
		events: NoteTextEvents = {},
		from?: KeptFrom,
		isExact = true
	): NoteText {
		const text = new NoteText(this, vault, path, hash, events, from, isExact);
		this.open.add(text);
		return text;
	}

	left(text: NoteText, end: Promise<void>) {
		this.open.delete(text);
		const key = JSON.stringify([text.vault, text.path]);
		const ends = this.ending.get(key) ?? new Set();
		this.ending.set(key, ends);
		ends.add(end);
		void end.finally(() => {
			ends.delete(end);
			if (ends.size === 0 && this.ending.get(key) === ends) this.ending.delete(key);
		});
	}

	/**
	 * Waits for the saves of such notes that were left. Read a note only after that. A save that
	 * gets no answer is not waited for: then this is false, and the text is still kept.
	 */
	async settled(vault: string, isAsked: (path: string) => boolean): Promise<boolean> {
		await this.leftBehind;
		const ends = [...this.ending].flatMap(([key, ends]) => {
			const [ofVault, path] = JSON.parse(key);
			return ofVault === vault && isAsked(path) ? [...ends] : [];
		});
		return endsWithin(Promise.all(ends), SETTLED_MS);
	}

	/** Whether texts of such notes are not saved, though nothing is being saved any more. */
	async hasUnsaved(vault: string, isAsked: (path: string) => boolean): Promise<boolean> {
		if (!(await this.settled(vault, isAsked))) return true;
		if (this.deps.kept.of(vault, isAsked).length > 0) return true;
		return this.deps.queue.hasQueued(vault, isAsked);
	}

	/**
	 * The text to go on with when `note` is opened: one that was not saved and was made from
	 * just this version. Others stay kept, and the user is told about them.
	 */
	async takeBack(vault: string, path: string, note: NoteDetail): Promise<KeptText | null> {
		const { kept, queue } = this.deps;
		const found = kept
			.of(vault, (candidate) => candidate === path)
			.filter(({ id, page }) => !this.opened(id) && this.isOurs(page));
		if (found.length === 0) return null;
		await queue.forget(vault, path);
		let back: KeptText | null = null;
		for (const { id } of found.reverse()) {
			// Read again, as another window can have changed it or gone on with it meanwhile.
			const candidate = kept.get(id);
			if (!candidate || !this.isOurs(candidate.page)) continue;
			if (isSavedAs(candidate.text, note)) {
				kept.remove(id, candidate.text);
			} else if (!back && isMadeFrom(candidate, note)) {
				back = candidate;
			} else if (!candidate.failed) {
				kept.fail(id, candidate.text, CHANGED);
			}
		}
		return back;
	}

	private isOurs(page: string): boolean {
		return page === this.deps.kept.page || this.gonePages.has(page);
	}

	/** The open text that `id` is kept for, or that goes on with it. */
	opened(id: string): NoteText | undefined {
		return [...this.open].find((text) => text.id === id || text.from?.id === id);
	}

	/** The open text that went on from the one with this first id. */
	openedFrom(firstId: string): NoteText | undefined {
		return [...this.open].find((text) => text.firstId === firstId);
	}

	/** Leaves a kept text without saving it, now and later. Only the one that the user has seen: a newer one stays. */
	async discardKept({ id, text: shown }: KeptFrom): Promise<boolean> {
		const { kept, queue } = this.deps;
		const text = kept.get(id);
		if (!text || !kept.remove(id, shown)) return false;
		// The queue has one text of a note, which can be that of another window.
		const others = kept.of(text.vault, (path) => path === text.path);
		await queue.forget(
			text.vault,
			text.path,
			others.map(({ text }) => text)
		);
		return true;
	}

	/**
	 * Saves this kept text. `replace` does it also if the note has another text by now. If another window goes on with the text before it
	 * is sent, that one saves it.
	 */
	async saveKept({ id, text: shown }: KeptFrom, replace = false): Promise<boolean> {
		const { kept, queue } = this.deps;
		const text = kept.get(id);
		if (!text) return false;
		const { vault, path } = text;
		const isStill = () => kept.get(id)?.text === shown;
		try {
			const note = await this.deps.getNote(vault, path);
			// Opened meanwhile: then the editor goes on with it.
			if (this.opened(id) || !isStill()) return false;
			if (isSavedAs(shown, note)) {
				await queue.forget(vault, path);
				return kept.remove(id, shown);
			}
			if (!replace && !isMadeFrom(text, note)) {
				await queue.forget(vault, path);
				kept.fail(id, shown, CHANGED);
				return false;
			}
			const again = this.openNote(vault, path, note.hash, {}, text, text.isExact ?? false);
			again.changed(shown);
			await again.leave();
			return kept.get(again.id) === null;
		} catch (error) {
			kept.fail(id, shown, failureOf(error));
			return false;
		}
	}

	/** Tries again what failed for a reason that may be over. */
	async saveFailed(): Promise<void> {
		for (const text of this.deps.kept.all()) {
			if (text.failed && text.failed.kind !== 'changed' && this.isOurs(text.page)) await this.saveKept(text);
		}
	}

	/** Saves what pages left that are gone. `whenGone` ends once a page is. */
	saveLeftBehind(whenGone: (page: string) => Promise<void>) {
		const { kept } = this.deps;
		const others = kept.all().filter(({ page }) => page !== kept.page);
		const saves = [...new Set(others.map(({ page }) => page))].map(async (page) => {
			await whenGone(page);
			this.gonePages.add(page);
			// Read again: that page may have saved it before it went.
			const left = kept.all().filter((text) => text.page === page);
			for (const text of left) if (!text.failed) await this.saveKept(text);
		});
		if (saves.length === 0) return;
		this.leftBehind = Promise.race([
			Promise.allSettled(saves),
			new Promise((resolve) => setTimeout(resolve, LEFT_BEHIND_MS))
		]);
	}

	/** Writes down what is not saved. Tells whether all of it outlives this page. */
	keepAll(): boolean {
		for (const text of this.open) text.keep();
		return this.deps.kept.outliveThisPage();
	}

	/** Saves the open notes now. */
	saveAll() {
		for (const text of this.open) {
			if (text.isUnsaved()) text.flush().catch(() => {});
		}
	}
}

function isConflict(error: unknown): boolean {
	return error instanceof ApiError && error.status === 409;
}

function isMadeFrom(kept: KeptText, note: NoteDetail): boolean {
	if (kept.hash === note.hash) return true;
	return kept.sending !== undefined && isSavedAs(kept.sending, note);
}

/** The text of a note that was opened, from its first change until it is saved. */
export class NoteText {
	/** That of the kept text. Nobody else writes one under it, see `KeptTexts.put`. */
	readonly id: string;
	/** The kept text that this one goes on with, until this one is in the storage itself. */
	from: KeptFrom | undefined;
	readonly firstId: string;
	readonly vault: string;
	readonly path: string;
	/** The version that the text was made from. Only that one is replaced. */
	hash: string;
	/** As in `KeptText`. */
	private readonly isExact: boolean;
	private readonly texts: NoteTexts;
	private readonly events: NoteTextEvents;
	private text: string | null = null;
	/** What was written down last. */
	private written: string | null = null;
	private keepTimer: ReturnType<typeof setTimeout> | null = null;
	private isLeft = false;
	/** Why the queue does not send it any more. */
	private givenUp: { error: unknown } | null = null;
	private readonly autoSave;

	constructor(
		texts: NoteTexts,
		vault: string,
		path: string,
		hash: string,
		events: NoteTextEvents,
		from: KeptFrom | undefined,
		isExact: boolean
	) {
		this.isExact = isExact;
		this.texts = texts;
		this.vault = vault;
		this.path = path;
		this.hash = hash;
		this.events = events;
		this.id = texts.deps.kept.newId();
		this.from = from;
		this.firstId = from ? (texts.firstIds.get(from.id) ?? from.id) : this.id;
		texts.firstIds.set(this.id, this.firstId);
		this.autoSave = createAutoSave({
			save: (content) => this.send(content),
			onSaving: () => events.onSaving?.(),
			onSaved: (hash) => events.onSaved?.(hash),
			onError: (error) => events.onError?.(error)
		});
	}

	changed(text: string) {
		this.text = text;
		this.autoSave.schedule(text);
		this.keepTimer ??= setTimeout(() => this.keep(), KEEP_MS);
	}

	/** The user wants this text instead of that version. */
	replace(hash: string) {
		this.hash = hash;
		this.keep();
	}

	/**
	 * Not once the note was left and someone else goes on with the text, or discarded it. That can also be another window. What is
	 * written down then is newer than what this one has, as the last that this one wrote is its whole text.
	 */
	private isWanted(): boolean {
		if (!this.isLeft) return true;
		const opened = this.texts.opened(this.id) ?? this;
		return opened === this && this.texts.deps.kept.get(this.id)?.text === this.text;
	}

	isUnsaved(): boolean {
		return this.autoSave.isUnsaved() || this.givenUp !== null;
	}

	/** Saves now, and rejects if that fails. `text` is saved also if it is the last one again. */
	flush(text?: string): Promise<void> {
		return this.autoSave.flush(text ?? (this.givenUp ? (this.text ?? undefined) : undefined));
	}

	/** Writes the text down for the case that it cannot be saved from here. */
	keep() {
		this.stopKeepTimer();
		if (this.text === null || !this.isUnsaved()) return;
		// The next page has to know it again if it arrived.
		const older = this.texts.sent.get(this.firstId)?.findLast((text) => text !== this.text);
		const { id, vault, path, text, isExact, hash } = this;
		const sending = older === undefined ? {} : { sending: older };
		const isStored = this.texts.deps.kept.put({ id, vault, path, text, isExact, hash, ...sending }, this.from);
		if (isStored) this.from = undefined;
		this.written = text;
	}

	/** Takes away what is written down for this text. */
	private unkeep() {
		const { kept } = this.texts.deps;
		kept.remove(this.id, this.written);
		if (this.from) kept.remove(this.from.id, this.from.text);
		this.from = undefined;
	}

	private stopKeepTimer() {
		if (this.keepTimer) clearTimeout(this.keepTimer);
		this.keepTimer = null;
	}

	/**
	 * Saves what is not saved yet, without anyone having to wait for it. If that fails, the text
	 * is kept for the user.
	 */
	leave(): Promise<void> {
		if (this.isLeft) return Promise.resolve();
		this.isLeft = true;
		this.keep();
		const end = this.end();
		this.texts.left(this, end);
		return end;
	}

	private async end(): Promise<void> {
		try {
			if (this.autoSave.isUnsaved()) await this.flush();
			else if (this.givenUp) throw this.givenUp.error;
		} catch (error) {
			if (this.isWanted()) this.texts.deps.kept.fail(this.id, this.text, failureOf(error));
		}
	}

	/** Leaves the note without its changes. */
	discard() {
		this.isLeft = true;
		this.stopKeepTimer();
		this.autoSave.cancel();
		this.givenUp = null;
		this.unkeep();
		this.texts.sent.delete(this.firstId);
		const end = this.flush().then(() => this.texts.deps.queue.forget(this.vault, this.path));
		this.texts.left(this, end.catch(() => {}));
	}

	/**
	 * Looks at the note on the disk after a change that this page did not hear of. It can be a text
	 * of our own, whose answer got lost or which another window saved: then this text goes on from
	 * there. Returns the version of anyone else, or null.
	 */
	async changeByOthers(): Promise<string | null> {
		for (let tries = 0; ; tries += 1) {
			const before = this.hash;
			const note = await this.texts.deps.getNote(this.vault, this.path, LOOK_MS);
			if (note.hash === this.hash) return null;
			// A save ended meanwhile, so this can be the version before that.
			if (this.hash !== before && tries < 3) continue;
			const own = this.texts.sent.get(this.firstId)?.find((text) => isSavedAs(text, note));
			if (own === undefined) return note.hash;
			this.arrived(own, note.hash);
			return null;
		}
	}

	private async isChangedByOthers(): Promise<boolean> {
		return (await this.changeByOthers().catch(() => '')) !== null;
	}

	private rememberSent(content: string) {
		const sent = (this.texts.sent.get(this.firstId) ?? []).filter((text) => text !== content);
		this.texts.sent.set(this.firstId, [...sent, content].slice(-MAX_SENT));
	}

	/** Older texts cannot arrive any more: the version that they were made from is gone. */
	private forgetSentUntil(content: string) {
		const sent = this.texts.sent.get(this.firstId) ?? [];
		const later = sent.slice(sent.indexOf(content) + 1);
		if (later.length > 0) this.texts.sent.set(this.firstId, later);
		else this.texts.sent.delete(this.firstId);
	}

	private gaveUp(error: unknown) {
		this.givenUp = { error };
		if (this.isLeft && this.isWanted()) this.texts.deps.kept.fail(this.id, this.text, failureOf(error));
		this.events.onGivenUp?.(error);
	}

	/** The queue was told that the note has another version. */
	private async refused(error: unknown) {
		this.givenUp = { error };
		if (!(await this.isChangedByOthers()) && this.isWanted()) {
			try {
				await this.flush();
				return;
			} catch (cause) {
				error = cause;
			}
		}
		if (this.isWanted()) this.gaveUp(error);
	}

	private async send(content: string): Promise<{ hash: string }> {
		const before = this.givenUp;
		try {
			return await this.sendOnce(content);
		} catch (error) {
			if (!isConflict(error) || (await this.isChangedByOthers())) throw this.stillGivenUp(before, error);
			try {
				return await this.sendOnce(content);
			} catch (error) {
				throw this.stillGivenUp(before, error);
			}
		}
	}

	/** What the queue gave up does not count as a change any more, so nobody else marks it if it fails again after the note was left. */
	private stillGivenUp(before: { error: unknown } | null, error: unknown): unknown {
		if (before && this.isWanted()) {
			this.givenUp = { error };
			if (this.isLeft) this.texts.deps.kept.fail(this.id, this.text, failureOf(error));
		}
		return error;
	}

	private async sendOnce(content: string): Promise<{ hash: string }> {
		this.givenUp = null;
		this.rememberSent(content);
		const result = await this.texts.deps.queue.save(this.vault, this.path, content, {
			expectedHash: this.hash,
			isExact: this.isExact,
			fallbackHash: this.hash,
			keepalive: this.texts.pageIsLeaving,
			isWanted: () => this.isWanted(),
			later: {
				onSending: () => this.events.onSaving?.(),
				onSent: (hash) => {
					this.arrived(content, hash);
					this.events.onSentLater?.(hash);
				},
				onError: () => this.events.onLaterError?.(),
				onGivenUp: (error) => {
					if (isConflict(error)) void this.refused(error);
					else this.gaveUp(error);
				}
			}
		});
		// The queue lives longer than this page, but does not show its texts to anyone.
		if (result.queued) {
			// What was written down can be older, and from now on this text does not count as unsaved.
			if (this.isWanted() && this.texts.deps.kept.get(this.id)?.text !== this.text) this.keep();
		} else {
			this.arrived(content, result.hash);
		}
		return result;
	}

	private arrived(content: string, hash: string) {
		// An answer that comes after a newer text was saved says nothing new.
		if (!this.texts.sent.get(this.firstId)?.includes(content)) return;
		const before = this.hash;
		this.hash = hash;
		this.forgetSentUntil(content);
		if (this.text === null || this.text === content) this.givenUp = null;
		if (this.isLeft && !this.isWanted()) {
			// Opened again before the answer came: that text was made from the one saved now.
			const next = this.texts.openedFrom(this.firstId);
			if (next?.hash === before) next.replace(hash);
			return;
		}
		if (this.text === null || this.text === content) {
			this.stopKeepTimer();
			this.unkeep();
		} else {
			// The newer text was made from what is saved now. If its own save failed, it still waits for the user.
			const { kept } = this.texts.deps;
			const failed = this.isLeft ? kept.get(this.id)?.failed : undefined;
			this.keep();
			if (failed) kept.fail(this.id, this.text, failed);
		}
	}
}

export const noteTexts = new NoteTexts();
