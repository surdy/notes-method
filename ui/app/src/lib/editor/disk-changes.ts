import { ApiError } from '../api/core.ts';
import { isNoteGone } from '../api/error-classify.ts';

/** What the user is told about the open note. `hash` is the version on the disk, if known. */
export type DiskNotice = { kind: 'changed'; hash?: string } | { kind: 'gone' };

/** The part of a `NoteText` that is needed here. */
export interface WatchedNote {
	readonly path: string;
	readonly hash: string;
	isUnsaved(): boolean;
	changeByOthers(): Promise<string | null>;
	replace(hash: string): void;
	flush(): Promise<void>;
}

export interface DiskChangesHost<Note extends WatchedNote> {
	/** The note on the screen. */
	note(): Note | null;
	show(notice: DiskNotice | null): void;
	/** The text on the screen was made from what is on the disk. */
	upToDate(note: Note): void;
	/**
	 * Reads the note and shows it, also instead of unsaved text if `discard`. It ends with
	 * `reset` and `opened`, or with `notLoaded`.
	 */
	load(note: Note, discard: boolean): Promise<void>;
	/** What a load that still runs will answer is out of date. */
	stopLoad(): void;
	/** `isLocked` may have changed. */
	lock(): void;
	/** The disk could not be read. `again` tries it once more. */
	failed(cause: unknown, again: () => void): void;
	currentHash(note: Note): Promise<string>;
}

/**
 * What happens on the disk to the note on the screen. Events, lists and answers only say that
 * something may have changed. What the user is told comes from a look at the disk, and only from
 * the last one: whatever is heard after a look or a load began is not in its answer.
 */
export class DiskChanges<Note extends WatchedNote> {
	private readonly host: DiskChangesHost<Note>;
	private notice: DiskNotice | null = null;
	/** The number of the last look, and of the one that runs. */
	private looks = 0;
	private runningLook = 0;
	/** The version of others is being loaded, or will be after the look that runs. */
	private load: { discard: boolean } | null = null;
	/** Which paths this window is moving. */
	private readonly moves = new Set<(path: string) => boolean>();
	/** Look again after the move, after the save, or after the look that runs. */
	private readonly later = { move: false, save: false, look: false };
	private isSaving = false;
	/** Versions heard of during a save. One of them can be what it writes. */
	private readonly heardInSave = new Set<string>();
	/** What was heard while no note was open: one may be being opened. */
	private missed = new Set<string>();
	private missedList: Set<string> | null = null;

	constructor(host: DiskChangesHost<Note>) {
		this.host = host;
	}

	private show(notice: DiskNotice | null) {
		this.notice = notice;
		this.host.show(notice);
	}

	/** No note is on the screen now. */
	reset() {
		this.show(null);
		this.looks += 1;
		this.load = null;
		this.isSaving = false;
		Object.assign(this.later, { move: false, save: false, look: false });
		this.missed.clear();
		this.missedList = null;
		this.heardInSave.clear();
	}

	/** A note is on the screen. What was heard since it was read is not in it. */
	opened() {
		const path = this.host.note()?.path;
		if (path === undefined) return;
		const isMissed = this.missed.has(path) || this.missedList?.has(path) === false;
		this.missed.clear();
		this.missedList = null;
		if (isMissed) void this.look();
	}

	/** Nobody may type in a note that is about to be replaced or that moves away. */
	isLocked(path: string): boolean {
		return this.load?.discard === true || this.isMoving(path);
	}

	private isMoving(path: string): boolean {
		return [...this.moves].some((isMoved) => isMoved(path));
	}

	/**
	 * This window moves such notes itself, so nobody has to be told that they are gone. Call what
	 * it returns when the new path is open, or when either of it failed.
	 */
	moving(isMoved: (path: string) => boolean): () => void {
		const move = (path: string) => isMoved(path);
		this.moves.add(move);
		this.host.lock();
		return () => {
			this.moves.delete(move);
			this.host.lock();
			if (this.later.move) void this.look();
		};
	}

	/** Someone, maybe this window, changed, moved or deleted the note. */
	heard(path: string, hash?: string) {
		const note = this.host.note();
		if (!note) this.missed.add(path);
		if (path !== note?.path) return;
		// Whatever is known or being read is older than this, so that also the version of the text
		// on the screen can be news. And without a version it cannot be an echo of a save.
		const isNews = this.notice?.kind === 'gone' || this.isLooking() || this.load !== null;
		if (isNews || hash === undefined) void this.look(hash);
		else if (hash === note.hash) return;
		else if (this.isSaving) this.heardInSave.add(hash);
		else void this.look(hash);
	}

	/** The list of notes was read again. */
	listed(paths: Iterable<string>) {
		const list = new Set(paths);
		const path = this.host.note()?.path;
		if (path === undefined) {
			this.missedList = list;
			return;
		}
		if (list.has(path) && this.notice?.kind !== 'gone' && !this.isLooking()) return;
		// Lists can come one after the other, so they do not overtake a look.
		if (this.isLooking()) this.later.look = true;
		else void this.look();
	}

	saving() {
		this.isSaving = true;
	}

	saved(hash: string) {
		// The notice can be about our own text, or over. But a later change by others stays.
		if (this.endSave(hash) || this.notice) void this.look(this.changedHash());
	}

	/** Tells whether the user is told about it here. */
	saveFailed(cause: unknown): boolean {
		const isHeld = this.endSave();
		if (isNoteGone(cause)) {
			this.gone();
			return true;
		}
		if (cause instanceof ApiError && cause.status === 409) {
			this.show({ kind: 'changed', hash: this.changedHash() });
			return true;
		}
		if (isHeld) void this.look();
		return false;
	}

	/** Tells whether something else than the version that was saved was heard of. */
	private endSave(saved?: string): boolean {
		const isHeld = this.later.save || [...this.heardInSave].some((hash) => hash !== saved);
		this.heardInSave.clear();
		this.isSaving = false;
		this.later.save = false;
		return isHeld;
	}

	gone() {
		const note = this.host.note();
		if (!note) return;
		// What still runs was asked before that.
		this.looks += 1;
		this.stopLoad();
		if (this.isMoving(note.path)) this.later.move = true;
		else this.show({ kind: 'gone' });
	}

	private changedHash(): string | undefined {
		return this.notice?.kind === 'changed' ? this.notice.hash : undefined;
	}

	/** Loads what is on the disk. `discard` is for changes that the user does not want any more. */
	async reload(discard: boolean): Promise<void> {
		const note = this.host.note();
		if (!note) return;
		this.looks += 1;
		this.load = { discard };
		this.host.lock();
		await this.host.load(note, discard);
	}

	notLoaded() {
		this.load = null;
		this.host.lock();
	}

	private stopLoad() {
		if (!this.load) return;
		this.host.stopLoad();
		this.notLoaded();
	}

	private isLooking(): boolean {
		return this.runningLook !== 0 && this.runningLook === this.looks;
	}

	/**
	 * After a change that may be of others. `hash` is its version, if known. Only the disk can
	 * tell whether it is a text of our own, or not there any more.
	 */
	async look(hash?: string): Promise<void> {
		const note = this.host.note();
		if (!note) return;
		if (this.isMoving(note.path)) {
			this.later.move = true;
			return;
		}
		this.later.move = false;
		this.later.look = false;
		const look = (this.looks += 1);
		this.runningLook = look;
		// A user who wants the version of others still gets it, but the one that is there now.
		if (this.load) this.host.stopLoad();
		const isOver = () => note !== this.host.note() || look !== this.looks;
		try {
			const theirs = await note.changeByOthers();
			if (isOver()) return;
			this.runningLook = 0;
			this.found(note, theirs);
		} catch (cause) {
			if (isOver()) return;
			this.runningLook = 0;
			this.notFound(note, cause, hash);
		}
		// A load reads the note again anyway.
		if (this.later.look && !this.load) void this.look(hash);
	}

	private found(note: Note, theirs: string | null) {
		const discard = this.load?.discard ?? false;
		if (discard || (theirs !== null && !note.isUnsaved())) {
			void this.reload(discard);
			return;
		}
		this.stopLoad();
		if (theirs === null) {
			this.show(null);
			this.host.upToDate(note);
			// Whoever opened the note hears of a failure.
			if (note.isUnsaved()) note.flush().catch(() => {});
		} else {
			this.tellChanged(theirs);
		}
	}

	private notFound(note: Note, cause: unknown, hash?: string) {
		if (isNoteGone(cause)) {
			this.gone();
			return;
		}
		this.stopLoad();
		if (note.isUnsaved() && this.notice?.kind !== 'gone') this.tellChanged(hash);
		else this.host.failed(cause, () => void this.look(hash));
	}

	private tellChanged(hash?: string) {
		// It can be the text that is being saved, in the words of the daemon. The end of the save
		// tells its version.
		if (this.isSaving && this.notice === null) this.later.save = true;
		else this.show({ kind: 'changed', hash });
	}

	/** Replaces the version that the user was told about, and not what comes after it. */
	async keepMine(): Promise<void> {
		const note = this.host.note();
		if (!note) return;
		let hash = this.changedHash();
		if (hash === undefined) {
			const { looks } = this;
			hash = await this.host.currentHash(note);
			// The user is told something else by now.
			if (note !== this.host.note() || looks !== this.looks) return;
		}
		note.replace(hash);
		this.show(null);
		note.flush().catch(() => {});
	}
}
