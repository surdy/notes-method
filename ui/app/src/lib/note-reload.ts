import { nameKey } from './editor/wikilink-resolver';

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
	/** The links of the embeds that show a picture or another file that is no note. */
	others: readonly string[];
}

/**
 * `titleOf` gives the title of a note. The daemon tells of a note `chart.png.md`, or one with the title `chart.png`, if a file `chart.png`
 * comes or goes: `![[chart.png]]` shows the note only without the file.
 */
export function isAffected(
	{ path, hash, files, isMissingSome, others }: PageFiles,
	change: VaultChange,
	titleOf: (path: string) => string | undefined = () => undefined
): boolean {
	if (change === 'any') return true;
	// Such as after a click on a task: the page has it already.
	const isKnown = (changed: string) => changed === path && change.hash !== undefined && change.hash === hash;
	if (change.hasNewNames && isMissingSome) return true;
	const shown = new Set(others.map(nameKey));
	const isLikeOther = (changed: string) =>
		shown.size > 0 && [changed.replace(/\.md$/i, ''), titleOf(changed) ?? ''].some((name) => shown.has(nameKey(name)));
	return change.paths.some((changed) => (files.has(changed) && !isKnown(changed)) || isLikeOther(changed));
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
