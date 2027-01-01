/** When the page of a note is loaded again after changes in the vault. */

/** What is new in a vault. `'any'`: nobody knows, or the daemon has started again. */
export type VaultChange = 'any' | { paths: string[]; hash?: string; hasNewNames: boolean };

export interface PageFiles {
	path: string;
	/** Of the note as it is shown. */
	hash: string;
	/** Of each part of the page, as on the disk. */
	files: ReadonlySet<string>;
	/** Whether something is embedded that is not there. */
	isMissingSome: boolean;
}

export function isAffected({ path, hash, files, isMissingSome }: PageFiles, change: VaultChange): boolean {
	if (change === 'any') return true;
	// Such as after a click on a task: the page has it already.
	const isKnown = (changed: string) => changed === path && change.hash !== undefined && change.hash === hash;
	return (change.hasNewNames && isMissingSome) || change.paths.some((changed) => files.has(changed) && !isKnown(changed));
}

interface Listed<Notes> {
	notes: Notes;
	misses: number;
}

/**
 * Whether files with the names of the embeds on a page have come or gone since the page was asked for. The daemon tells of a picture only by
 * a note that is called like it, and that one can be gone as well, or have another title by then. So this compares the lists of notes,
 * whatever comes first: the event, the list or the page. It asks for nothing itself, so each new or failed list leads to one load at most.
 */
export class NamesOnPage<Notes extends { length: number }> {
	/** Of the page that is shown. One that did not arrive changes nothing here, so the next list asks for it again. */
	private shown: Listed<Notes> | null = null;
	/** Of the page that is on its way. */
	private asked: Listed<Notes> | null = null;
	/** How many lists could not be had. Nobody knows what was new in those. */
	private misses = 0;

	constructor(private readonly areSame: (links: string[], before: Notes, after: Notes) => boolean) {}

	/** Another note is shown. */
	forget() {
		this.shown = this.asked = null;
	}

	/** Before a page is asked for, with the list of then. What this gives is for `end`. */
	ask(notes: Notes): Listed<Notes> {
		this.asked = { notes, misses: this.misses };
		return this.asked;
	}

	end(asked: Listed<Notes>, hasArrived: boolean) {
		if (this.asked !== asked) return;
		this.asked = null;
		if (hasArrived) this.shown = asked;
	}

	miss() {
		this.misses += 1;
	}

	/** `links` are those of the embeds that are on the page. */
	hasOther(links: string[], notes: Notes): boolean {
		const before = this.asked ?? this.shown;
		// An empty list is none: at the start the page can be there first. The list that comes then is the one it is compared with.
		if (before && !before.notes.length) before.notes = notes;
		if (!before || !links.length) return false;
		return before.misses !== this.misses || (before.notes !== notes && !this.areSame(links, before.notes, notes));
	}
}

/** Programs write a file in several steps, and one change can be told in several events. */
const QUIET_MS = 200;
/** While there is a change again and again, the page is loaded so often. */
const MOST_MS = 2000;
/** The browser gets as much time for other things as so many loads take. */
const REST = 3;
/** But a very long page must not show what is old for minutes. */
const LONGEST_REST = 10_000;

/** Puts together what is asked for in a short time. Only one load runs at once. */
export class Reloads {
	private timer: ReturnType<typeof setTimeout> | undefined;
	/** When the first of the changes came that are not on the page. */
	private since: number | null = null;
	private isRunning = false;
	private restsUntil = 0;

	/** `canRun` says whether the page is seen. If not, it is loaded at the first `ask` or `wake` after that. */
	constructor(
		private readonly load: () => Promise<void>,
		private readonly canRun: () => boolean
	) {}

	ask() {
		this.since ??= Date.now();
		this.wait(QUIET_MS);
	}

	/** The page may be seen again. */
	wake() {
		if (this.since !== null) this.wait(0);
	}

	/** Another note is shown. */
	forget() {
		clearTimeout(this.timer);
		this.since = null;
		this.restsUntil = 0;
	}

	private wait(quiet: number) {
		clearTimeout(this.timer);
		if (this.isRunning || this.since === null) return;
		const now = Date.now();
		const due = Math.max(Math.min(now + quiet, this.since + MOST_MS), this.restsUntil);
		this.timer = setTimeout(() => void this.run(), Math.max(due - now, 0));
	}

	private async run() {
		if (!this.canRun()) return;
		this.since = null;
		this.isRunning = true;
		const start = Date.now();
		try {
			await this.load();
		} finally {
			this.isRunning = false;
			this.restsUntil = Date.now() + Math.min(REST * (Date.now() - start), LONGEST_REST);
			this.wait(QUIET_MS);
		}
	}
}
