/** What the reader has done with a page stays when the note is shown again: the place, players and the focus. */
import { nameOf } from './note-dress';

/** What a reader looks at. */
const TEXTS = 'h1, h2, h3, h4, h5, h6, p, li, tr, pre, dt, dd';
const FOCUSABLE = 'a, audio, button, input, select, summary, textarea, video, [tabindex]';

/** The text at the top of the window, and how far from the top it is. */
type Place = { name: string; index: number; count: number; offset: number };
type Focus = { localName: string; index: number };

export interface Kept {
	/** Runs what changes the page. */
	swap: (change: () => void) => void;
	isBegun: () => boolean;
	/** The page is complete, or there will be no more of it. */
	end: () => void;
}

/** `focus` is what had it before the page was changed. */
export function keepReader(element: HTMLElement, scroller: HTMLElement, focus = focusIn(element)): Kept {
	const players = new KeptPlayers();
	let place: Place | null = null;
	let top = 0;
	let isBegun = false;

	const goBack = (isComplete: boolean) => {
		// Whoever scrolls in the meantime wants to be there.
		if (!place || scroller.scrollTop !== top) return void (place = null);
		const texts = element.querySelectorAll(TEXTS);
		if (!isComplete && texts.length <= place.index) return;
		const text = find(texts, place);
		if (text) scroller.scrollTop += text.getBoundingClientRect().top - scroller.getBoundingClientRect().top - place.offset;
		place = null;
	};

	return {
		swap(change) {
			if (!isBegun) {
				isBegun = true;
				top = scroller.scrollTop;
				if (top > 0) place = placeOf(element, scroller);
				// It stays as long as it is while parts of it are not there. The browser would find a place of its own.
				element.style.minHeight = `${element.offsetHeight}px`;
				scroller.style.setProperty('overflow-anchor', 'none');
				players.takeFrom(element);
			}
			change();
			players.putInto(element);
			goBack(false);
		},
		isBegun: () => isBegun,
		end() {
			if (!isBegun) return;
			goBack(true);
			players.stop();
			element.style.minHeight = '';
			scroller.style.removeProperty('overflow-anchor');
			const active = document.activeElement;
			if (!focus || (active && active !== document.body)) return;
			const next = element.querySelectorAll<HTMLElement>(FOCUSABLE)[focus.index];
			if (next?.localName === focus.localName) next.focus({ preventScroll: true });
		}
	};
}

export function focusIn(element: Element): Focus | null {
	const active = document.activeElement;
	if (!active || !element.contains(active)) return null;
	const index = [...element.querySelectorAll(FOCUSABLE)].indexOf(active as HTMLElement);
	return index < 0 ? null : { localName: active.localName, index };
}

function placeOf(element: Element, scroller: Element): Place | null {
	const { top } = scroller.getBoundingClientRect();
	const texts = element.querySelectorAll(TEXTS);
	for (const [index, text] of texts.entries()) {
		const rect = text.getBoundingClientRect();
		// One with others in it can begin far above.
		if (rect.bottom <= top || (rect.top < top && text.querySelector(TEXTS))) continue;
		const name = nameOf(text);
		if (name) return { name, index, count: texts.length, offset: rect.top - top };
	}
	return null;
}

/** The same text, which can be further up or down now. */
function find(texts: NodeListOf<Element>, { name, index, count }: Place): Element | null {
	// If the change is below it, and if it is above.
	const starts = [index, texts.length - count + index];
	for (let far = 0; far < Math.max(texts.length, count); far += 1) {
		for (const at of starts.flatMap((start) => [start - far, start + far])) {
			if (texts[at] && nameOf(texts[at]) === name) return texts[at];
		}
	}
	return null;
}

type Player = HTMLAudioElement | HTMLVideoElement;

/** A player that is moved within the document at once goes on. */
class KeptPlayers {
	private readonly players: Player[] = [];
	private readonly back = new Set<Player>();
	private readonly shelf = document.createElement('div');

	/** Those that somebody has used. */
	takeFrom(element: Element) {
		for (const player of element.querySelectorAll<Player>('audio, video')) {
			if (!player.paused || player.currentTime > 0) this.players.push(player);
		}
		if (this.players.length === 0) return;
		this.shelf.hidden = true;
		document.body.append(this.shelf);
		this.shelf.append(...this.players);
	}

	putInto(element: Element) {
		if (this.players.length === 0) return;
		const others = [...element.querySelectorAll<Player>('audio, video')].filter((player) => !this.back.has(player));
		for (const player of [...this.players]) {
			const isSame = (other: Player) => other.localName === player.localName && addressOf(other) === addressOf(player);
			const at = others.findIndex(isSame);
			if (at < 0) continue;
			const [other] = others.splice(at, 1);
			this.players.splice(this.players.indexOf(player), 1);
			other.replaceWith(player);
			this.back.add(player);
			takeOver(player, other);
		}
	}

	/** The page does not have them any more. */
	stop() {
		for (const player of this.players.splice(0)) player.pause();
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
