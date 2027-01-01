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
	/** Texts that the storage did not take, and the one that it still had then. They go with the page. */
	private readonly onlyHere = new Map<string, { kept: KeptText; stored: string | null }>();
	private readonly storage: TextStorage | null;

	constructor(storage: TextStorage | null) {
		this.storage = storage;
	}

	newId = newId;

	/**
	 * Writes a text down in the place of `known`, the one that the caller wrote or read there. Nothing is written if there is another
	 * one: see `change`. If nothing is there, the text is new, or was taken for saved too early.
	 */
	put(kept: Omit<KeptText, 'page' | 'at'>, known: string | null = null): boolean {
		const next = { ...kept, page: this.page, at: Date.now() };
		if (this.get(kept.id) === null) {
			this.write(next);
			return true;
		}
		if (this.hasNewerStored(kept.id)) {
			this.onlyHere.delete(kept.id);
			return false;
		}
		return this.change(kept.id, [known, kept.text], () => next);
	}

	/**
	 * All that changes a text which is there comes through here. Another window can go on with the same one, so what the caller has read
	 * can be old after any wait. `known` is that. If there is another text now, it is a newer one and stays, and the result is false.
	 */
	private change(id: string, known: (string | null)[], change: (now: KeptText) => KeptText | null): boolean {
		const now = this.get(id);
		if (now === null || !known.includes(now.text)) return false;
		const next = change(now);
		if (next) this.write(next);
		else this.delete(id);
		return true;
	}

	/** Another window wrote to the storage after it had not taken the text of this page. */
	private hasNewerStored(id: string): boolean {
		const own = this.onlyHere.get(id);
		const stored = own ? this.read(PREFIX + id) : null;
		return own !== undefined && stored !== null && stored.text !== own.stored;
	}

	private write(kept: KeptText) {
		try {
			if (!this.storage || this.hasNewerStored(kept.id)) throw new Error('Not for the storage');
			this.storage.setItem(PREFIX + kept.id, JSON.stringify(kept));
			this.onlyHere.delete(kept.id);
		} catch {
			const before = this.onlyHere.get(kept.id);
			const stored = before ? before.stored : (this.read(PREFIX + kept.id)?.text ?? null);
			this.onlyHere.set(kept.id, { kept, stored });
		}
		if (kept.failed || this.isShown(kept.id)) this.refresh();
	}

	private isShown(id: string): boolean {
		return get(this.failures).some((kept) => kept.id === id);
	}

	get(id: string): KeptText | null {
		return this.onlyHere.get(id)?.kept ?? this.read(PREFIX + id);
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
		return this.change(id, [text], (now) => ({ ...now, failed }));
	}

	/** Takes this text away. */
	remove(id: string, text: string | null): boolean {
		return this.change(id, [text], () => null);
	}

	private delete(id: string) {
		const isOfOther = this.hasNewerStored(id);
		this.onlyHere.delete(id);
		try {
			if (!isOfOther) this.storage?.removeItem(PREFIX + id);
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
		for (const { kept } of this.onlyHere.values()) found.set(kept.id, kept);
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
