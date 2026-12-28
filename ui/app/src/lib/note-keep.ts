/**
 * What the reader has done with a page stays when the note is shown again: the place, what is folded, players and the focus.
 *
 * Only what is surely the same gets it, see `sameIn`: a key that is pressed after the change must not count for another task.
 * Nothing here goes by a number alone, as there can be more or less above.
 */
import { foldBox, foldName, isFolded, nameOf, startedFolded } from './note-dress';
import type { ShownPage } from './note-page';

type Pause = () => Promise<void>;
type Tasks = ShownPage['tasks'];

/** What a reader looks at. */
const TEXTS = 'h1, h2, h3, h4, h5, h6, p, li, tr, pre, dt, dd';
const FOCUSABLE = 'a, audio, button, input, select, summary, textarea, video, [tabindex]';
const FOLDS = '.callout.is-collapsible, details';
const PLAYERS = 'audio, video';
/** So many texts from the top of the window are looked at for one that is there again. */
const NEAR = 200;

export interface Kept {
	/** Looks at both pages, and folds the new one as the old one is. */
	ready: (nodes: ParentNode, tasks: Tasks, pause: Pause) => Promise<void>;
	/** Runs what changes the page. */
	swap: (change: () => void) => void;
	isBegun: () => boolean;
	/** The page is complete, or there will be no more of it. */
	end: () => void;
}

export interface Before {
	/** Those of the page that is there. */
	tasks: Tasks | null;
	/** What had it before the page was changed. */
	focus: Element | null;
	/** `focus` is a task that was clicked, so its line is another one now. */
	isClicked: boolean;
}

export function keepReader(element: HTMLElement, scroller: HTMLElement, { tasks, focus, isClicked }: Before): Kept {
	const players = new KeptPlayers();
	let same: (old: Element) => Element | null = () => null;
	let nextFocus: Element | null = null;
	/** The old page as it is now, and what is in the new one instead. */
	let texts: Element[] = [];
	const folds: { old: Element; next: Element; isFolded: boolean }[] = [];
	let place: { text: Element; offset: number } | null = null;
	let top = 0;
	let isBegun = false;

	const goBack = () => {
		if (!place || !element.contains(place.text)) return;
		const { text, offset } = place;
		place = null;
		// Whoever scrolls in the meantime wants to be there.
		if (scroller.scrollTop !== top) return;
		scroller.scrollTop += text.getBoundingClientRect().top - scroller.getBoundingClientRect().top - offset;
	};
	const findPlace = () => {
		const { top } = scroller.getBoundingClientRect();
		let far = 0;
		for (let at = firstSeen(element, scroller, texts); at < texts.length; at += 1) {
			const old = texts[at];
			// Chromium would lay out what is hidden there, again for each question.
			if (old.closest('details:not([open])')) continue;
			const rect = old.getBoundingClientRect();
			// One with others in it can begin far above.
			if (rect.bottom <= top || (rect.top < top && old.querySelector(TEXTS))) continue;
			const text = same(old);
			if (text) return { text, offset: rect.top - top };
			if (++far > NEAR) break;
		}
		return null;
	};
	const begin = () => {
		isBegun = true;
		// Whatever was folded since.
		for (const { old, next, isFolded: wasFolded } of folds) if (isFolded(old) !== wasFolded) foldBox(next);
		top = scroller.scrollTop;
		if (top > 0) place = findPlace();
		// It stays as long as it is while parts of it are not there. The browser would find a place of its own.
		element.style.minHeight = `${element.offsetHeight}px`;
		scroller.style.setProperty('overflow-anchor', 'none');
		players.takeFrom(element, same);
	};

	return {
		async ready(nodes, newTasks, pause) {
			const [before, after] = [await namesIn(element, tasks, pause), await namesIn(nodes, newTasks, pause)];
			same = sameIn(before, after);
			nextFocus = focus && (isClicked ? sameClicked(focus, before, after, tasks, newTasks) : same(focus));
			texts = [...element.querySelectorAll(TEXTS)];
			for (const next of nodes.querySelectorAll(FOLDS)) {
				await pause();
				startedFolded(next);
			}
			for (const old of element.querySelectorAll(FOLDS)) {
				await pause();
				const next = same(old);
				if (!next) continue;
				const [now, was] = [isFolded(old), startedFolded(old)];
				// What the note says counts if the reader has done nothing, or if the note says something else now.
				if (now !== was && isFolded(next) === was) foldBox(next);
				folds.push({ old, next, isFolded: now });
			}
		},
		swap(change) {
			if (!isBegun) begin();
			change();
			players.putInto(element);
			goBack();
		},
		isBegun: () => isBegun,
		end() {
			if (!isBegun) return;
			goBack();
			players.stop();
			element.style.minHeight = '';
			scroller.style.removeProperty('overflow-anchor');
			const active = document.activeElement;
			if (!focus || (active && active !== document.body)) return;
			const target = nextFocus && element.contains(nextFocus) ? (nextFocus as HTMLElement) : element;
			target.focus({ preventScroll: true });
		}
	};
}

/**
 * Where in `texts` the first one is that can be seen. With tens of thousands above it, to ask each for its place takes a second.
 * If it is not sure, the result is the start.
 */
function firstSeen(element: Element, scroller: Element, texts: Element[]): number {
	const { left, top, width, height } = scroller.getBoundingClientRect();
	for (let y = 1; y < height; y += 8) {
		const text = document.elementFromPoint?.(left + width / 2, top + y)?.closest(TEXTS);
		// One with others in it can begin far above.
		if (!text || !element.contains(text) || text.querySelector(TEXTS)) continue;
		let [from, to] = [0, texts.length];
		while (from < to) {
			const middle = (from + to) >> 1;
			const isBefore = texts[middle].compareDocumentPosition(text) & Node.DOCUMENT_POSITION_FOLLOWING;
			if (isBefore) from = middle + 1;
			else to = middle;
		}
		return texts[from] === text ? from : 0;
	}
	return 0;
}

export function focusIn(element: Element): Element | null {
	const active = document.activeElement;
	return active !== element && element.contains(active) ? active : null;
}

/** What each element is called, all that are called so, in their order, and which one of them it is. */
type Names = { of: Map<Element, { name: string; nth: number }>; all: Map<string, Element[]> };

async function namesIn(page: ParentNode, tasks: Tasks | null, pause: Pause): Promise<Names> {
	const names: Names = { of: new Map(), all: new Map() };
	const kinds: [string, (element: Element) => string][] = [
		[FOLDS, (it) => `fold ${foldName(it)}`],
		[PLAYERS, (it) => `player ${it.localName} ${addressOf(it)}`],
		[FOCUSABLE, (it) => `focus ${focusName(it, tasks)}`],
		[TEXTS, (it) => `text ${it.localName} ${nameOf(it)}`]
	];
	for (const [selector, nameFor] of kinds) {
		for (const element of page.querySelectorAll(selector)) {
			await pause();
			// Such as a `summary`, which can be more than one of them.
			if (names.of.has(element)) continue;
			const name = nameFor(element);
			if (!names.all.has(name)) names.all.set(name, []);
			names.of.set(element, { name, nth: names.all.get(name)!.push(element) - 1 });
		}
	}
	return names;
}

/** All that says what a key does there. */
function focusName(element: Element, tasks: Tasks | null): string {
	// The text of its line, with the status.
	const task = tasks?.get(element);
	if (task) return `task ${task.hash}`;
	const code = element.classList.contains('copy-code-button') && element.closest('.code-box')?.querySelector('code');
	const embed = element.closest('.internal-embed')?.getAttribute('src');
	const says = ['role', 'aria-label', 'href', 'data-href', 'type'].map((name) => element.getAttribute(name));
	return JSON.stringify([element.localName, nameOf(code || element), embed, ...says]);
}

/**
 * The element of the new page that is surely the one of the old page: it has the same name, there are as many of that name as
 * before, and it has the same place among them.
 */
function sameIn(before: Names, after: Names): (old: Element) => Element | null {
	return (old) => {
		const it = before.of.get(old);
		if (!it) return null;
		const news = after.all.get(it.name);
		return news?.length === before.all.get(it.name)!.length ? news[it.nth] : null;
	};
}

/** The task whose line has changed is at the same place in the file, and all tasks before it are as they were. */
function sameClicked(old: Element, before: Names, after: Names, tasks: Tasks | null, newTasks: Tasks): Element | null {
	const inOrder = (names: Names, tasks: Tasks | null) =>
		[...names.of.keys()].flatMap((box) => {
			const task = tasks?.get(box);
			return task ? [{ box, task }] : [];
		});
	const [olds, news] = [inOrder(before, tasks), inOrder(after, newTasks)];
	const at = olds.findIndex(({ box }) => box === old);
	const [one, other] = [olds[at], news[at]];
	if (!one || other?.task.mark !== one.task.mark || nameOfTask(one.box) !== nameOfTask(other.box)) return null;
	const isAsBefore = ({ task: { mark, hash } }: (typeof olds)[0], at: number) =>
		news[at].task.mark === mark && news[at].task.hash === hash;
	return olds.slice(0, at).every(isAsBefore) ? other.box : null;
}

const nameOfTask = (box: Element) => nameOf(box.closest('li') ?? box);

type Player = HTMLAudioElement | HTMLVideoElement;

/** A player that is moved within the document at once goes on. */
class KeptPlayers {
	/** Those that somebody has used, and which ones they are in the new page. */
	private players: { player: Player; next: Element | null }[] = [];
	private readonly shelf = document.createElement('div');

	takeFrom(element: Element, same: (old: Element) => Element | null) {
		for (const player of element.querySelectorAll<Player>(PLAYERS)) {
			if (!player.paused || player.currentTime > 0) this.players.push({ player, next: same(player) });
		}
		if (this.players.length === 0) return;
		this.shelf.hidden = true;
		document.body.append(this.shelf);
		this.shelf.append(...this.players.map(({ player }) => player));
	}

	putInto(element: Element) {
		this.players = this.players.filter(({ player, next }) => {
			if (!next || !element.contains(next)) return true;
			next.replaceWith(player);
			takeOver(player, next as Player);
			return false;
		});
	}

	/** The page does not have them any more. */
	stop() {
		for (const { player } of this.players.splice(0)) player.pause();
		this.shelf.remove();
	}
}

/** `player` gets what `other` says about itself. */
function takeOver(player: Player, other: Player) {
	const sources = (it: Player) => [it, ...it.querySelectorAll('source')].map((source) => source.getAttribute('src')).join('\n');
	const isMoved = sources(player) !== sources(other);
	const { currentTime, paused, playbackRate } = player;
	for (const { name } of [...player.attributes]) if (!other.hasAttribute(name)) player.removeAttribute(name);
	for (const { name, value } of other.attributes) if (player.getAttribute(name) !== value) player.setAttribute(name, value);
	if (!isMoved) return;
	// The daemon has started again, and does not know the old address.
	player.replaceChildren(...other.childNodes);
	player.load();
	player.playbackRate = playbackRate;
	player.currentTime = currentTime;
	if (!paused) player.play().catch(() => {});
}

/** Without the proof, which is another one after each start of the daemon. */
export function addressOf(player: Element): string {
	const address = player.getAttribute('src') ?? player.querySelector('source')?.getAttribute('src') ?? '';
	if (!URL.canParse(address)) return address;
	const url = new URL(address);
	if (/\/api\/v\/[^/]+\/file\//.test(url.pathname)) url.searchParams.delete('k');
	return url.href;
}
