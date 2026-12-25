import { ApiError } from '../api/core.ts';
import { isNoteGone } from '../api/error-classify.ts';
import { createExternalChangeDedup, type ExternalChangeOutcome } from './external-change-dedup.ts';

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
	/** Shows the version of others. */
	load(note: Note): void;
	/** The disk could not be read. `again` tries it once more. */
	failed(cause: unknown, again: () => void): void;
	currentHash(note: Note): Promise<string>;
}

/** So long after this window moved a note it may still show it under its old path. */
const MOVED_MS = 1_000;

function isOfOthers({ kind }: ExternalChangeOutcome): boolean {
	return kind === 'reload' || kind === 'conflict';
}

/**
 * What happens on the disk to the note on the screen. Events and answers only say that something
 * may have changed. What the user is told comes from a look at the disk.
 */
export class DiskChanges<Note extends WatchedNote> {
	private readonly host: DiskChangesHost<Note>;
	private readonly dedup = createExternalChangeDedup(() => this.host.note()?.hash ?? null);
	private notice: DiskNotice | null = null;
	private looks = 0;
	private isPaused = false;
	private pauseEnd: ReturnType<typeof setTimeout> | undefined;
	private isHeard = false;

	constructor(host: DiskChangesHost<Note>) {
		this.host = host;
	}

	private show(notice: DiskNotice | null) {
		this.notice = notice;
		this.host.show(notice);
	}

	/** Another note, or none, is on the screen now. */
	reset() {
		this.show(null);
		this.looks += 1;
		this.isHeard = false;
		this.dedup.reset();
	}

	/** While this window moves the note itself, nobody has to be told that it is gone. */
	pause() {
		clearTimeout(this.pauseEnd);
		this.isPaused = true;
	}

	resume() {
		clearTimeout(this.pauseEnd);
		this.pauseEnd = setTimeout(() => {
			this.isPaused = false;
			if (this.isHeard) void this.look();
		}, MOVED_MS);
	}

	/** Someone, maybe this window, changed, moved or deleted the note. */
	heard(path: string, hash?: string) {
		const note = this.host.note();
		if (path !== note?.path) return;
		// Back again, and maybe with the version that was there before.
		if (this.notice?.kind === 'gone') void this.look(hash);
		else if (isOfOthers(this.dedup.handle({ path, hash }, note.isUnsaved()))) void this.look(hash);
	}

	/** Looks if the open note is not one of the notes that there are. */
	listed(paths: Iterable<string>) {
		const path = this.host.note()?.path;
		if (path === undefined) return;
		for (const candidate of paths) if (candidate === path) return;
		this.heard(path);
	}

	/** A version that this window wrote in another way than by saving the text. */
	wrote(hash: string) {
		this.dedup.rememberHash(hash);
	}

	saving() {
		this.dedup.beginSave();
	}

	saved(hash: string) {
		const outcomes = this.dedup.recordSavedHash(hash);
		// The notice can be about our own text, or over. But a later change by others stays.
		if (outcomes.some(isOfOthers) || this.notice) void this.look(this.changedHash());
	}

	/** Tells whether the user is told about it here. */
	saveFailed(cause: unknown): boolean {
		const outcomes = this.dedup.cancelSave();
		if (isNoteGone(cause)) {
			this.gone();
			return true;
		}
		if (cause instanceof ApiError && cause.status === 409) {
			this.show({ kind: 'changed', hash: this.changedHash() });
			return true;
		}
		if (outcomes.some(isOfOthers)) void this.look();
		return false;
	}

	gone() {
		// A look that still runs was before that.
		this.looks += 1;
		this.show({ kind: 'gone' });
	}

	private changedHash(): string | undefined {
		return this.notice?.kind === 'changed' ? this.notice.hash : undefined;
	}

	/**
	 * After a change that may be of others. `hash` is its version, if known. Only the disk can
	 * tell whether it is a text of our own, or not there any more.
	 */
	async look(hash?: string): Promise<void> {
		if (this.isPaused) {
			this.isHeard = true;
			return;
		}
		this.isHeard = false;
		const note = this.host.note();
		if (!note) return;
		const look = (this.looks += 1);
		const isOver = () => note !== this.host.note() || look !== this.looks;
		let theirs: string | null;
		try {
			theirs = await note.changeByOthers();
		} catch (cause) {
			if (isOver()) return;
			if (isNoteGone(cause)) this.gone();
			else if (note.isUnsaved() && this.notice?.kind !== 'gone') {
				this.show({ kind: 'changed', hash });
			} else this.host.failed(cause, () => void this.look(hash));
			return;
		}
		if (isOver()) return;
		if (theirs === null) {
			this.dedup.rememberHash(note.hash);
			this.show(null);
			this.host.upToDate(note);
			// Whoever opened the note hears of a failure.
			if (note.isUnsaved()) note.flush().catch(() => {});
		} else if (note.isUnsaved()) {
			this.show({ kind: 'changed', hash: theirs });
		} else {
			this.host.load(note);
		}
	}

	/** Replaces the version that the user was told about, and not what comes after it. */
	async keepMine(): Promise<void> {
		const note = this.host.note();
		if (!note) return;
		const hash = this.changedHash() ?? (await this.host.currentHash(note));
		if (note !== this.host.note()) return;
		note.replace(hash);
		this.show(null);
		note.flush().catch(() => {});
	}
}
