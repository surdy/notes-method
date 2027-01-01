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
	/** The id of the text that this one goes on from. That one counts for nothing while this one is there. */
	from?: string;
	/** Set once the text waits for the user. */
	failed?: KeptFailure;
}

type TextStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem' | 'key' | 'length'>;

const ENTRY = 'notesmith:kept:';
/** Why the entry with the same id waits for the user. */
const MARK = 'notesmith:kept-mark:';
/** Entries of older apps, which changed them. */
const OLD_ENTRY = 'notesmith:kept-text:';
const MARK_MS = 24 * 60 * 60 * 1000;

function newId(): string {
	const numbers = [...crypto.getRandomValues(new Uint32Array(4))];
	return numbers.map((number) => number.toString(36)).join('-');
}

function parse(raw: string | null): Record<string, unknown> | null {
	try {
		const value = JSON.parse(raw ?? 'null');
		return typeof value === 'object' ? value : null;
	} catch {
		return null;
	}
}

function parseText(raw: string | null, id?: string): KeptText | null {
	const kept = parse(raw);
	const isText = ['id', 'page', 'vault', 'path', 'text'].every((name) => typeof kept?.[name] === 'string');
	return kept && isText ? ({ ...kept, ...(id === undefined ? {} : { id }) } as unknown as KeptText) : null;
}

/** An old entry with another text is another one. So its id has a number that is made of the text (FNV-1a, and the length). */
function parseOld(raw: string | null): KeptText | null {
	const kept = parseText(raw);
	if (!kept) return null;
	let sum = 0x811c9dc5;
	for (let at = 0; at < kept.text.length; at += 1) sum = Math.imul(sum ^ kept.text.charCodeAt(at), 0x01000193);
	return { ...kept, id: `${kept.id}#${kept.text.length}-${sum >>> 0}` };
}

/**
 * Keeps texts until they are saved. They are in the local storage, because that is written at
 * once: also a page that is about to go can still use it, and the next one finds them there.
 *
 * Windows are processes of their own, so nobody can compare an entry and change it in one step. So an entry never changes: each text has an
 * id of its own, and what comes late, like a mark or a removal, can only mean that text and no newer one. Who goes on from a text stores the
 * next one first and then removes the one before. At worst a text is there twice.
 */
export class KeptTexts {
	readonly page = newId();
	private readonly failures = writable<KeptText[]>([]);
	/** The texts that wait for the user, the oldest first. */
	readonly failed: Readable<KeptText[]> = this.failures;
	/** What the storage did not take. It goes with the page. */
	private readonly onlyHere = new Map<string, KeptText>();
	private readonly marksHere = new Map<string, KeptFailure>();
	private readonly storage: TextStorage | null;

	constructor(storage: TextStorage | null) {
		this.storage = storage;
	}

	/** Writes a text down, which goes on from the one with the id `from`. Returns its id. */
	put(text: Omit<KeptText, 'id' | 'page' | 'at' | 'from' | 'failed'>, from?: string | null): string {
		const wasShown = this.isShown(from);
		const last = from ? this.onlyHere.get(from) : undefined;
		if (last) this.forgetHere(last.id);
		const before = last ? last.from : (from ?? undefined);
		const next: KeptText = { ...text, id: newId(), page: this.page, at: Date.now(), from: before };
		if (this.store(next) || this.storeInPlaceOf(before, next)) this.removeFrom(before);
		else this.onlyHere.set(next.id, next);
		if (wasShown) this.refresh();
		return next.id;
	}

	private store(kept: KeptText): boolean {
		return this.write(ENTRY + kept.id, JSON.stringify(kept));
	}

	private write(key: string, value: string): boolean {
		try {
			this.storage?.setItem(key, value);
			return this.storage !== null;
		} catch {
			return false;
		}
	}

	private read(key: string): string | null {
		try {
			return this.storage?.getItem(key) ?? null;
		} catch {
			return null;
		}
	}

	private erase(key: string) {
		try {
			this.storage?.removeItem(key);
		} catch {
			// Then there was nothing to remove either.
		}
	}

	/**
	 * A storage that is nearly full has no room for both. Nothing may come between these calls: if the page ends there, the text is lost.
	 */
	private storeInPlaceOf(id: string | undefined, next: KeptText): boolean {
		const raw = id ? this.read(ENTRY + id) : null;
		const last = parseText(raw);
		if (raw === null || last?.page !== this.page) return false;
		// Nothing would hide those any more.
		this.removeFrom(last.from);
		this.erase(ENTRY + id);
		if (this.store(next)) return true;
		this.write(ENTRY + id, raw);
		return false;
	}

	/** The entry with this id, also if another one goes on from it. */
	private entry(id: string): KeptText | null {
		const here = this.onlyHere.get(id) ?? parseText(this.read(ENTRY + id), id);
		if (here || !id.includes('#')) return here;
		const old = parseOld(this.read(OLD_ENTRY + id.slice(0, id.lastIndexOf('#'))));
		return old?.id === id ? old : null;
	}

	/** Not one that another text goes on from. */
	get(id: string | null): KeptText | null {
		return this.all().find((kept) => kept.id === id) ?? null;
	}

	/** Lets this text wait for the user. */
	fail(id: string | null, failed: KeptFailure) {
		if (!id || !this.get(id)) return;
		const here = this.onlyHere.get(id);
		if (here && this.store(here)) {
			this.onlyHere.delete(id);
			this.removeFrom(here.from);
		}
		// Without its text, a mark in the storage says nothing to anyone, and would stay there.
		const isStored = !this.onlyHere.has(id) && this.write(MARK + id, JSON.stringify({ failed, at: Date.now() }));
		if (isStored) this.marksHere.delete(id);
		else this.marksHere.set(id, failed);
		this.refresh();
	}

	/** Takes this text away. */
	remove(id: string) {
		const wasShown = this.isShown(id);
		this.removeFrom(id);
		if (wasShown) this.refresh();
	}

	/** With all that it goes on from, the oldest first: if the page ends in between, none of those comes back. */
	private removeFrom(last: string | undefined) {
		const ids: string[] = [];
		for (let id = last; id && !ids.includes(id); id = this.entry(id)?.from) ids.unshift(id);
		for (const id of ids) {
			if (!this.onlyHere.has(id) && this.entry(id)) {
				this.erase(id.includes('#') ? OLD_ENTRY + id.slice(0, id.lastIndexOf('#')) : ENTRY + id);
			}
			this.erase(MARK + id);
			this.forgetHere(id);
		}
	}

	private forgetHere(id: string) {
		this.onlyHere.delete(id);
		this.marksHere.delete(id);
	}

	private isShown(id: string | null | undefined): boolean {
		return get(this.failures).some((kept) => kept.id === id);
	}

	private keys(): string[] {
		try {
			const { storage } = this;
			return Array.from({ length: storage?.length ?? 0 }, (_, index) => storage?.key(index) ?? '');
		} catch {
			// What this page has is still there.
			return [];
		}
	}

	/** All of them, the oldest first. */
	all(): KeptText[] {
		const entries = [...this.onlyHere.values()];
		const marks = new Map<string, unknown>();
		for (const key of this.keys()) {
			const isOld = key.startsWith(OLD_ENTRY);
			if (key.startsWith(MARK)) marks.set(key.slice(MARK.length), parse(this.read(key))?.failed);
			if (!isOld && !key.startsWith(ENTRY)) continue;
			const kept = isOld ? parseOld(this.read(key)) : parseText(this.read(key), key.slice(ENTRY.length));
			if (kept) entries.push(kept);
		}
		for (const [id, failed] of this.marksHere) marks.set(id, failed);
		const isOver = new Set(entries.map(({ from }) => from));
		return entries
			.filter(({ id }) => !isOver.has(id))
			.map((kept) => ({ ...kept, failed: (marks.get(kept.id) as KeptFailure | undefined) ?? kept.failed }))
			.sort((left, right) => left.at - right.at);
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
		const failed = this.all().filter((kept) => kept.failed);
		// What is on the screen stays as it is while another window writes other texts.
		if (JSON.stringify(failed) !== JSON.stringify(get(this.failures))) this.failures.set(failed);
	}

	/** A mark can come after its entry was removed. It means nothing then, but should not stay forever. */
	removeOldMarks() {
		for (const key of this.keys().filter((key) => key.startsWith(MARK))) {
			const at = parse(this.read(key))?.at;
			const isOld = typeof at === 'number' && Date.now() - at > MARK_MS;
			if (isOld && !this.entry(key.slice(MARK.length))) this.erase(key);
		}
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
