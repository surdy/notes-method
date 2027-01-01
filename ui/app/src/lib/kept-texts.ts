import { get, writable, type Readable } from 'svelte/store';

/** Why a text could not be saved. */
export interface KeptFailure {
	/** `changed`: the note has another text now, which a save would replace. */
	kind: 'changed' | 'other';
	message: string;
}

/** The text of a note that is not known to be saved. */
export interface KeptText {
	id: string;
	/** The page that wrote it. */
	page: string;
	at: number;
	vault: string;
	path: string;
	text: string;
	/** The text has the line endings and the byte order mark of the file. Older apps wrote only LF, and did not say so. */
	isExact?: boolean;
	/** The version of the note that was changed, or empty if nobody knows it. */
	hash: string;
	/** An older text that was on its way. The note has it if that save arrived. */
	sending?: string;
	/** Set once the text waits for the user. */
	failed?: KeptFailure;
}

/** A kept text that another one goes on from. */
export type KeptFrom = Pick<KeptText, 'id' | 'text'>;

type TextStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem' | 'key' | 'length'>;

const PREFIX = 'notesmith:kept-text:';

function newId(): string {
	return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

function parse(raw: string | null): KeptText | null {
	try {
		const kept = JSON.parse(raw ?? 'null');
		const strings = [kept?.id, kept?.page, kept?.vault, kept?.path, kept?.text];
		return strings.every((value) => typeof value === 'string') ? kept : null;
	} catch {
		return null;
	}
}

/**
 * Keeps texts until they are saved. They are in the local storage, because that is written at
 * once: also a page that is about to go can still use it, and the next one finds them there.
 */
export class KeptTexts {
	readonly page = newId();
	private readonly failures = writable<KeptText[]>([]);
	/** The texts that wait for the user, the oldest first. */
	readonly failed: Readable<KeptText[]> = this.failures;
	/** Texts that the storage did not take, and the one there that each goes on from. They go with the page. */
	private readonly onlyHere = new Map<string, { kept: KeptText; from?: KeptFrom }>();
	private readonly storage: TextStorage | null;

	constructor(storage: TextStorage | null) {
		this.storage = storage;
	}

	newId = newId;

	/**
	 * Writes a text down. Windows are processes of their own, so nobody can compare and write in one step. So each text has an id of its
	 * own, and only who made that id writes other texts under it, until it has failed. Who goes on with the text of another id names it as
	 * `from`: it is taken away once this one is stored, and then the result is true. At worst a text is there twice.
	 */
	put(kept: Omit<KeptText, 'page' | 'at'>, from?: KeptFrom): boolean {
		this.write({ ...kept, page: this.page, at: Date.now() }, from);
		return !this.onlyHere.has(kept.id);
	}

	/** Changes what is known of a text, or takes it away, if it still is the one that the caller has read. */
	private change(id: string, text: string | null, change: (now: KeptText) => KeptText | null): boolean {
		const now = this.onlyHere.get(id)?.kept ?? this.read(PREFIX + id);
		if (now === null || now.text !== text) return false;
		const next = change(now);
		if (next) this.write(next);
		else this.delete(id);
		return true;
	}

	private write(kept: KeptText, from = this.onlyHere.get(kept.id)?.from) {
		try {
			if (!this.storage) throw new Error('No storage');
			this.storage.setItem(PREFIX + kept.id, JSON.stringify(kept));
			this.onlyHere.delete(kept.id);
			if (from) this.remove(from.id, from.text);
		} catch {
			this.onlyHere.set(kept.id, { kept, from });
		}
		if (kept.failed || this.isShown(kept.id)) this.refresh();
	}

	private isShown(id: string): boolean {
		return get(this.failures).some((kept) => kept.id === id);
	}

	/** Not one that another text goes on from here, also if the storage still has it. */
	get(id: string): KeptText | null {
		return this.all().find((kept) => kept.id === id) ?? null;
	}

	private read(key: string): KeptText | null {
		try {
			return parse(this.storage?.getItem(key) ?? null);
		} catch {
			return null;
		}
	}

	/** Lets this text wait for the user. */
	fail(id: string, text: string | null, failed: KeptFailure): boolean {
		return this.get(id) !== null && this.change(id, text, (now) => ({ ...now, failed }));
	}

	/** Takes this text away. */
	remove(id: string, text: string | null): boolean {
		return this.change(id, text, () => null);
	}

	private delete(id: string) {
		const from = this.onlyHere.get(id)?.from;
		this.onlyHere.delete(id);
		if (from) this.remove(from.id, from.text);
		try {
			this.storage?.removeItem(PREFIX + id);
		} catch {
			// Then there was nothing to remove either.
		}
		if (this.isShown(id)) this.refresh();
	}

	/** All of them, the oldest first. */
	all(): KeptText[] {
		const found = new Map<string, KeptText>();
		try {
			for (let index = 0; index < (this.storage?.length ?? 0); index += 1) {
				const key = this.storage?.key(index);
				const kept = key?.startsWith(PREFIX) ? this.read(key) : null;
				if (kept) found.set(kept.id, kept);
			}
		} catch {
			// What this page has is still there.
		}
		for (const { kept, from } of this.onlyHere.values()) {
			if (from && found.get(from.id)?.text === from.text) found.delete(from.id);
			found.set(kept.id, kept);
		}
		return [...found.values()].sort((left, right) => left.at - right.at);
	}

	of(vault: string, isAsked: (path: string) => boolean): KeptText[] {
		return this.all().filter((kept) => kept.vault === vault && isAsked(kept.path));
	}

	/** Whether all texts are still there when this page is gone. */
	outliveThisPage(): boolean {
		return this.onlyHere.size === 0;
	}

	/** Also after another window changed something. */
	refresh() {
		this.failures.set(this.all().filter((kept) => kept.failed));
	}
}

function localStorageIfAny(): Storage | null {
	try {
		return typeof localStorage === 'undefined' ? null : localStorage;
	} catch {
		return null;
	}
}

export const keptTexts = new KeptTexts(localStorageIfAny());
