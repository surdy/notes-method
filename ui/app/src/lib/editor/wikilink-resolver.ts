import type { NoteSummary } from '$lib/api';

/**
 * To which note a link leads. The index of the daemon goes by the same rules, and both have the cases of `test-fixtures/link-resolution`
 * in their tests. Both reading views and the editor use it.
 *
 * Outcomes:
 *  - `path` set            → navigate directly.
 *  - `path` null, candidates → no note has the name; let the user pick one that is like it or create a new one.
 *  - `path` null, no candidates → dead link; offer to create the note.
 */
export interface WikilinkResolution {
	path: string | null;
	/** Fuzzy alternatives to offer when no note has the name. */
	candidates: NoteSummary[];
	/** The note name with any `#anchor` stripped (used for labels/creation). */
	name: string;
}

/** Drop a trailing `#heading` anchor and surrounding whitespace. */
export function stripAnchor(target: string): string {
	return target.split('#')[0]?.trim() ?? '';
}

/** The heading or the `^block` that a target names, or null. */
export function anchorOf(target: string): string | null {
	const at = target.indexOf('#');
	return at < 0 ? null : target.slice(at + 1).trim() || null;
}

function withoutExt(path: string): string {
	return path.replace(/\.md$/i, '');
}

function basename(path: string): string {
	return withoutExt(path).split('/').pop() ?? '';
}

/** How the library writes a path. */
function normal(text: string): string {
	return text.normalize('NFC').replaceAll('\u00a0', ' ');
}

/** What is the same for all names that a link does not tell apart. */
function keyOf(text: string): string {
	return normal(text).toLowerCase();
}

/**
 * The shortest first, then by the alphabet. Only the disk tells some apart, and then the one that is written as the library does comes
 * first. `resolve.rs` in `notesmith-index` has the same order.
 */
function byPlace(a: Placed, b: Placed): number {
	const isOther = (it: Placed) => Number(it.path !== it.normal);
	return a.normal.length - b.normal.length || compare(a.normal, b.normal) || isOther(a) - isOther(b) || compare(a.path, b.path);
}

/** By code points, as the daemon does. */
function compare(a: string, b: string): number {
	if (a === b) return 0;
	const [left, right] = [Array.from(a), Array.from(b)];
	const at = left.findIndex((it, index) => it !== right[index]);
	if (at < 0) return left.length - right.length;
	return left[at].codePointAt(0)! - (right[at]?.codePointAt(0) ?? -1);
}

interface Placed {
	path: string;
	/** How the library writes it. */
	normal: string;
}

interface File {
	path: string;
	key: string;
	isNote: boolean;
}

/** The answers that are kept for one list of notes. A note has fewer links, but one can write new ones for a whole day. */
const MOST_ANSWERS = 10_000;

interface Names {
	/** The files by the key of their name, the best first. Of those that are no notes, only the ones with the name of a note. */
	files: Map<string, File[]>;
	/** The best for each whole path. */
	byKey: Map<string, File>;
	/** The notes by the key of their title, the best first. */
	titles: Map<string, { path: string; title: string }[]>;
	/** Where a link leads, by the folder of its note and what it says. Thousands of files can have one name. */
	answers: Map<string, string | null>;
}

/** Made once for each list of notes, as the editor asks for all links of a note at every change. */
const known = new WeakMap<NoteSummary[], Names>();

function namesOf(notes: NoteSummary[]): Names {
	let names = known.get(notes);
	if (names) return names;
	names = { files: new Map(), byKey: new Map(), titles: new Map(), answers: new Map() };
	const add = <T>(map: Map<string, T[]>, key: string, value: T) => {
		const all = map.get(key);
		if (all) all.push(value);
		else map.set(key, [value]);
	};
	const others = new Set(notes.flatMap((it) => it.other_files ?? []));
	const files = [
		...notes.map(({ path, title }) => ({ path, normal: normal(path), title, isNote: true })),
		...[...others].map((path) => ({ path, normal: normal(path), title: '', isNote: false }))
	];
	for (const { path, normal, title, isNote } of files.sort(byPlace)) {
		const key = normal.toLowerCase();
		const file = { path, key, isNote };
		add(names.files, key.slice(key.lastIndexOf('/') + 1), file);
		if (!names.byKey.has(key)) names.byKey.set(key, file);
		if (title) add(names.titles, keyOf(title), { path, title });
	}
	known.set(notes, names);
	return names;
}

/** The path that a link with `./` or `../` at its start means. More of these than there are folders do no harm. */
function withoutDots(link: string, folder: string): string {
	let above = folder;
	let rest = link;
	for (;;) {
		if (rest.startsWith('./')) {
			rest = rest.slice(2);
		} else if (rest.startsWith('../')) {
			rest = rest.slice(3);
			above = above.slice(0, above.slice(0, -1).lastIndexOf('/') + 1);
		} else {
			return rest === link ? link : above + rest;
		}
	}
}

/** The rules of Obsidian, as `resolver.rs` in `notesmith-ofm` has them. */
function fileFor(name: string, names: Names, folder: string): File | null {
	const key = keyOf(name);
	const isWhole = key.startsWith('/');
	const link = isWhole ? key.slice(1) : withoutDots(key, folder);
	for (const wanted of [link, `${link}.md`]) {
		const whole = names.byKey.get(wanted);
		if (whole) return whole;
		if (isWhole) continue;
		const files = names.files.get(wanted.slice(wanted.lastIndexOf('/') + 1)) ?? [];
		const isIt = ({ key }: File) => key.endsWith(wanted);
		const best = (folder && files.find((it) => it.key.startsWith(folder) && isIt(it))) || files.find(isIt);
		if (best) return best;
	}
	return null;
}

function titleFor(name: string, names: Names): string | null {
	const titled = names.titles.get(keyOf(name)) ?? [];
	const wanted = normal(name);
	return (titled.find((it) => normal(it.title) === wanted) ?? titled[0])?.path ?? null;
}

/**
 * Split a wikilink name into an optional folder and a title, so a link like
 * `[[Projects/Roadmap]]` creates `Roadmap` inside `Projects`.
 */
export function splitWikilinkTarget(name: string): { folder?: string; title: string } {
	const clean = withoutExt(name).trim();
	const idx = clean.lastIndexOf('/');
	if (idx === -1) return { title: clean };
	const folder = clean.slice(0, idx).trim();
	const title = clean.slice(idx + 1).trim();
	return folder ? { folder, title } : { title };
}

/**
 * The note that a link leads to. `from` is the path of the note that has the link, as notes near it come first. The editor asks for each link
 * at every change, so this may not look at all notes each time.
 */
export function noteFor(target: string, notes: NoteSummary[], from: string | null = null): string | null {
	const name = stripAnchor(target);
	if (!name) return null;
	const names = namesOf(notes);
	const source = keyOf(from ?? '');
	const folder = source.slice(0, source.lastIndexOf('/') + 1);
	// No path has this character.
	const asked = `${folder}\0${name}`;
	const known = names.answers.get(asked);
	if (known !== undefined) return known;
	const file = fileFor(name, names, folder);
	// Another file is nothing to open here, but the link does not mean a note either.
	const path = file ? (file.isNote ? file.path : null) : titleFor(name, names);
	if (names.answers.size >= MOST_ANSWERS) names.answers.clear();
	names.answers.set(asked, path);
	return path;
}

/**
 * Whether the same files and notes have the names of these links in both lists. Where a link leads, and what the page of a note has of an
 * embedded file, can only be something else if not.
 */
export function haveSameNames(links: Iterable<string>, before: NoteSummary[], after: NoteSummary[]): boolean {
	const [old, now] = [namesOf(before), namesOf(after)];
	const isSame = <T extends { path: string }>(a: T[] = [], b: T[] = []) => a.length === b.length && a.every(({ path }, at) => path === b[at].path);
	const wanted = new Set<string>();
	for (const link of links) {
		const key = keyOf(stripAnchor(link));
		// A title is that of the whole link, but the daemon tells of a file by the notes that have its name as their title.
		wanted.add(key).add(key.slice(key.lastIndexOf('/') + 1));
	}
	return [...wanted].every(
		(name) =>
			isSame(old.files.get(name), now.files.get(name)) &&
			isSame(old.files.get(`${name}.md`), now.files.get(`${name}.md`)) &&
			isSame(old.titles.get(name), now.titles.get(name))
	);
}

/** Like `noteFor`, and if there is none, what the user can have meant. Only for a click, as this looks at all notes. */
export function resolveWikilink(target: string, notes: NoteSummary[], from: string | null = null): WikilinkResolution {
	const name = stripAnchor(target);
	if (!name) return { path: null, candidates: [], name: '' };

	const path = noteFor(target, notes, from);
	if (path) return { path, candidates: [], name };

	const lower = name.toLowerCase();
	// Fuzzy: substring match on basename/title/path (capped).
	const seen = new Set<string>();
	const candidates: NoteSummary[] = [];
	for (const n of notes) {
		if (seen.has(n.path)) continue;
		const hay = `${basename(n.path)} ${n.title ?? ''} ${withoutExt(n.path)}`.toLowerCase();
		if (hay.includes(lower)) {
			candidates.push(n);
			seen.add(n.path);
			if (candidates.length >= 8) break;
		}
	}
	return { path: null, candidates, name };
}
