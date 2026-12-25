import { ApiError } from './api/core.ts';
import { getNote, type NoteDetail } from './api/notes.ts';
import { createAutoSave } from './editor/auto-save.ts';
import { keptTexts, type KeptFailure, type KeptText, type KeptTexts } from './kept-texts.ts';
import { isSavedAs } from './note-source.ts';
import { saveQueue, type SaveQueue } from './save-queue.ts';

/** Told about the saves of one note, also of those that end after the note was left. */
export interface NoteTextEvents {
	onSaving?: () => void;
	onSaved?: (hash: string) => void;
	onError?: (error: unknown) => void;
	/** The same for a save that the queue sends later. */
	onSentLater?: (hash: string) => void;
	onLaterError?: () => void;
}

export interface NoteTextDependencies {
	queue: Pick<SaveQueue, 'save' | 'forget' | 'hasQueued'>;
	kept: KeptTexts;
	getNote: (vault: string, path: string) => Promise<NoteDetail>;
}

/** So often a text that changes is written down. */
const KEEP_MS = 200;
/** How long to wait for what a page left that may still be there. */
const LEFT_BEHIND_MS = 500;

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

	constructor(dependencies: Partial<NoteTextDependencies> = {}) {
		this.deps = { queue: saveQueue, kept: keptTexts, getNote, ...dependencies };
	}

	/** `id` is that of a kept text which this one goes on with. */
	openNote(
		vault: string,
		path: string,
		hash: string | null,
		events: NoteTextEvents = {},
		id?: string
	): NoteText {
		const text = new NoteText(this, vault, path, hash, events, id);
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

	/** Waits for the saves of such notes that were left. Read a note only after that. */
	async settled(vault: string, isAsked: (path: string) => boolean): Promise<void> {
		await this.leftBehind;
		const ends = [...this.ending].flatMap(([key, ends]) => {
			const [ofVault, path] = JSON.parse(key);
			return ofVault === vault && isAsked(path) ? [...ends] : [];
		});
		await Promise.all(ends);
	}

	/** Whether texts of such notes are not saved, though nothing is being saved any more. */
	async hasUnsaved(vault: string, isAsked: (path: string) => boolean): Promise<boolean> {
		await this.settled(vault, isAsked);
		if (this.deps.kept.of(vault, isAsked).length > 0) return true;
		return this.deps.queue.hasQueued(vault, isAsked);
	}

	/**
	 * The text to go on with when `note` is opened: one that was not saved and was made from
	 * just this version. Others stay kept, and the user is told about them.
	 */
	async takeBack(vault: string, path: string, note: NoteDetail): Promise<KeptText | null> {
		const { kept, queue } = this.deps;
		const own = new Set([...this.open].map((text) => text.id));
		const found = kept
			.of(vault, (candidate) => candidate === path)
			.filter(({ id, page }) => !own.has(id) && this.isOurs(page));
		if (found.length === 0) return null;
		await queue.forget(vault, path);
		let back: KeptText | null = null;
		for (const candidate of found.reverse()) {
			if (isSavedAs(candidate.text, note)) {
				kept.remove(candidate.id);
			} else if (!back && isMadeFrom(candidate, note)) {
				back = candidate;
			} else if (!candidate.failed) {
				kept.fail(candidate.id, CHANGED);
			}
		}
		return back;
	}

	private isOurs(page: string): boolean {
		return page === this.deps.kept.page || this.gonePages.has(page);
	}

	/** Saves a kept text. `replace` does it also if the note has another text by now. */
	async saveKept(id: string, replace = false): Promise<boolean> {
		const { kept, queue } = this.deps;
		const text = kept.get(id);
		if (!text) return true;
		const { vault, path } = text;
		try {
			const note = await this.deps.getNote(vault, path);
			// Opened meanwhile: then the editor goes on with it.
			if ([...this.open].some((open) => open.id === id)) return false;
			if (isSavedAs(text.text, note)) {
				await queue.forget(vault, path);
				kept.remove(id);
				return true;
			}
			if (!replace && !isMadeFrom(text, note)) {
				await queue.forget(vault, path);
				kept.fail(id, CHANGED);
				return false;
			}
			const again = this.openNote(vault, path, note.hash, {}, id);
			again.changed(text.text);
			await again.leave();
		} catch (error) {
			kept.fail(id, failureOf(error));
		}
		return kept.get(id) === null;
	}

	/** Tries again what failed for a reason that may be over. */
	async saveFailed(): Promise<void> {
		for (const { id, page, failed } of this.deps.kept.all()) {
			if (failed && failed.kind !== 'changed' && this.isOurs(page)) await this.saveKept(id);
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
			for (const { id, failed } of left) if (!failed) await this.saveKept(id);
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

const CHANGED: KeptFailure = {
	kind: 'changed',
	message: 'The note was changed somewhere else meanwhile.'
};

function failureOf(error: unknown): KeptFailure {
	const status = error instanceof ApiError ? error.status : null;
	if (status === 409) return CHANGED;
	if (status === 404) return { kind: 'other', message: 'The note is not there any more.' };
	return { kind: 'other', message: error instanceof Error ? error.message : 'Unknown reason.' };
}

function isMadeFrom(kept: KeptText, note: NoteDetail): boolean {
	if (kept.hash === null || kept.hash === note.hash) return true;
	return kept.sending !== undefined && isSavedAs(kept.sending, note);
}

/** The text of a note that was opened, from its first change until it is saved. */
export class NoteText {
	readonly id: string;
	readonly vault: string;
	readonly path: string;
	/** The version that the text was made from. None replaces every version. */
	hash: string | null;
	private readonly texts: NoteTexts;
	private readonly events: NoteTextEvents;
	private text: string | null = null;
	private sending: string | null = null;
	private keepTimer: ReturnType<typeof setTimeout> | null = null;
	private isLeft = false;
	/** Why the queue does not send it any more. */
	private givenUp: { error: unknown } | null = null;
	private readonly autoSave;

	constructor(
		texts: NoteTexts,
		vault: string,
		path: string,
		hash: string | null,
		events: NoteTextEvents,
		id = texts.deps.kept.newId()
	) {
		this.texts = texts;
		this.vault = vault;
		this.path = path;
		this.hash = hash;
		this.events = events;
		this.id = id;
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

	isUnsaved(): boolean {
		return this.autoSave.isUnsaved();
	}

	/** Saves now, and rejects if that fails. `text` is saved also if it is the last one again. */
	flush(text?: string): Promise<void> {
		return this.autoSave.flush(text);
	}

	/** Writes the text down for the case that it cannot be saved from here. */
	keep() {
		this.stopKeepTimer();
		if (this.text === null || !this.isUnsaved()) return;
		this.texts.deps.kept.put({
			id: this.id,
			vault: this.vault,
			path: this.path,
			text: this.text,
			hash: this.hash,
			...(this.sending !== null && this.sending !== this.text ? { sending: this.sending } : {})
		});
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
			if (this.isUnsaved()) await this.flush();
			else if (this.givenUp) throw this.givenUp.error;
		} catch (error) {
			this.texts.deps.kept.fail(this.id, failureOf(error));
		}
	}

	/** Leaves the note without its changes. */
	discard() {
		this.isLeft = true;
		this.stopKeepTimer();
		this.autoSave.cancel();
		const { kept, queue } = this.texts.deps;
		kept.remove(this.id);
		const end = this.flush().then(() => queue.forget(this.vault, this.path));
		this.texts.left(this, end.catch(() => {}));
	}

	private async send(content: string): Promise<{ hash: string }> {
		this.sending = content;
		this.givenUp = null;
		try {
			const result = await this.texts.deps.queue.save(this.vault, this.path, content, {
				expectedHash: this.hash,
				fallbackHash: this.hash,
				keepalive: this.texts.pageIsLeaving,
				later: {
					onSending: () => this.events.onSaving?.(),
					onSent: (hash) => {
						this.arrived(content, hash);
						this.events.onSentLater?.(hash);
					},
					onError: () => this.events.onLaterError?.(),
					onGivenUp: (error) => {
						this.givenUp = { error };
						if (this.isLeft) this.texts.deps.kept.fail(this.id, failureOf(error));
					},
					onDiscarded: () => this.texts.deps.kept.remove(this.id)
				}
			});
			// The queue lives longer than this page, but does not show its texts to anyone.
			if (result.queued) {
				if (!this.texts.deps.kept.get(this.id)) this.keep();
			} else {
				this.arrived(content, result.hash);
			}
			return result;
		} catch (error) {
			const hash = await this.hashIfThere(content, error);
			if (hash === null) throw error;
			this.arrived(content, hash);
			return { hash };
		} finally {
			this.sending = null;
		}
	}

	/** After a conflict: an answer can get lost, and then the note has this text already. */
	private async hashIfThere(content: string, error: unknown): Promise<string | null> {
		if (!(error instanceof ApiError && error.status === 409)) return null;
		try {
			const note = await this.texts.deps.getNote(this.vault, this.path);
			return isSavedAs(content, note) ? note.hash : null;
		} catch {
			return null;
		}
	}

	private arrived(content: string, hash: string) {
		this.hash = hash;
		this.givenUp = null;
		this.sending = null;
		if (this.text === null || this.text === content) {
			this.stopKeepTimer();
			this.texts.deps.kept.remove(this.id);
		} else {
			// The newer text was made from what is saved now.
			this.keep();
		}
	}
}

export const noteTexts = new NoteTexts();
