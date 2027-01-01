/**
 * The page of a note in parts, as `/api/v/{vault}/page/…` gives it: the note itself, and each note that is
 * embedded in it. Only this module puts such a page together.
 *
 * Neither the note nor the daemon is trusted, which can be a remote one, old or bad. So nothing here
 * relies on what `notesmith-ofm` has cleaned:
 *
 * 1. The answer has limits that hold before it is read, and the HTML has to be written as the library writes it.
 *    Then the browser has nothing to repair, and how much it has to do is known before.
 * 2. Each part is read and cleaned by itself, so what is wrong in one cannot change another.
 * 3. What is to go into the page is weighed before the browser lays it out, see `layout-cost.ts`.
 * 4. This happens in slices of some milliseconds, so the window answers also while a large page is made.
 *    The first ones are shown before the last ones are read.
 * 5. The parts are put together as elements. **Nothing writes them as text again**: an embed has a `div` also
 *    where it is in a paragraph, and text that says so is read in another way.
 *
 * The rules are narrower than those of `safe-html.ts`, which shows the pages of the old route.
 */
import createDOMPurify, { type Config, type DOMPurify } from 'dompurify';
import { API_BASE } from './api/core';
import { BLOCKS, directionOfText, hasColumns, HEAVY, LayoutCost, LETTERS, WHOLE } from './layout-cost';
import { autos, partLongLines, stretches, type Line } from './long-lines';
import { pauses } from './pauses';
import { localLink } from './safe-html';

export interface PagePart {
	/** The note that the text is from. Its links start there. */
	file: string;
	/** What an embed has around the note. The first part has none. */
	frame: string;
	html: string;
}

/** A task of the note, by the place of its box in the file. */
export interface PageTask {
	mark: number;
	hash: string;
	alike: number;
	status_char: string;
	group: 'open' | 'done';
}

export interface PageHeading {
	/** The byte of the file where it starts. */
	mark: number;
	level: number;
	/** What the page shows of it. */
	text: string;
}

export type PageAnswer =
	| {
			parts: PagePart[];
			/** Drawn for this answer. What a note says about parts and tasks does not have it. */
			key: string;
			/** Of the whole file. */
			hash: string;
			tasks: PageTask[];
			/** Those of the note itself, in its order. Older daemons do not say. */
			headings?: PageHeading[];
			/** If the page was asked for with the place of a search: how much text its element has before it, if that is on the page. */
			hit?: { before: number | null };
	  }
	| { refused: string };

export interface ShownPage {
	/** The boxes that can be clicked. No element says so, and nothing on the page can change it. */
	tasks: WeakMap<Element, PageTask>;
	/** For each embed that is shown, the note that is in it. */
	files: WeakMap<Element, string>;
	/** Where the reader wants to be, if the page was asked for with a place. */
	place: Element | null;
	/** By the marks in the answer. A heading that the page does not have is missing. */
	headings: Map<number, Element>;
}

/**
 * For a whole answer, all parts together. The library stays below them with any note of a normal size: one with 1 MiB of text,
 * 2,000 tasks and 300 embeds has a fifth of it. At each of them the browser is never busy for much more than
 * three seconds, as measured in Chromium and WebKit. They are for what would stop the window, and not for long notes.
 * Made-up text can be worse: a table with 200,000 random Chinese signs, nearly all of them rare, takes Chromium six seconds.
 */
export const LIMITS = {
	/** Also as one text. */
	bytes: 16 * 1024 * 1024,
	parts: 5000,
	tasks: 100_000,
	/** The library stops there too. */
	headings: 10_000,
	/** Elements and texts. Some elements count as more, see `HEAVY`. */
	nodes: 500_000,
	/** Of sound and films. The others are only their names: with 2,000 of them, WebKit does nothing else for 20 seconds. */
	players: 200,
	/** Of gradients, see `limitGradients`. As much as 200 simple ones, or 20 that repeat, which take WebKit about five seconds if each fills the window. */
	gradients: 2200,
	/** So many elements with columns in one another. Chromium lays each out several times, with what is in it: twelve take it half a minute. */
	columns: 2,
	/** Of elements in one another. The library stops at 400 in each part. */
	depth: 500,
	/** On one element. The library stops at 64, and has some of its own. */
	attributes: 100,
	/**
	 * Of what the browser reads or lays out in one go: a paragraph, a block of code, a table, a `select`, an icon. A node is
	 * one, and `layout-cost.ts` says how much letters are. It takes about three seconds for so much. A
	 * table of 5,000 rows and 5 columns has 30,000 of it, and a log of 1 MiB in a block of code has about as many.
	 */
	block: 250_000,
	/** The same for all that is on the page. That is about two minutes, in which the window can be used. */
	work: 10_000_000,
	/** In one list. For each stretch that is added, WebKit lays out all of them. */
	items: 10_000,
	/** That the browser reads at once, if there is a place to part them. It takes some milliseconds. */
	piece: 1000
};

/** On the empty `span` where a part belongs: the key and the number of the part. */
const PART = 'data-ns-part';
/** On the box of a task: the key and the place in the file. */
const MARK = 'data-ns-mark';
/** On the element where the reader wants to be: the key. */
const AT = 'data-ns-at';
/** On a heading of the note itself: the key and the place in the file. */
const HEADING = 'data-ns-heading';
/** In a frame, the element for the note. */
const PLACE = 'markdown-preview-view';

/** All that the library writes, but for `slot` and `title`, which do nothing here. */
export const ELEMENTS = [
	...['a', 'abbr', 'acronym', 'address', 'article', 'aside', 'audio', 'b', 'bdi', 'bdo', 'big'],
	...['blockquote', 'br', 'button', 'caption', 'center', 'cite', 'code', 'col', 'colgroup', 'data'],
	...['dd', 'del', 'details', 'dfn', 'dir', 'div', 'dl', 'dt', 'em', 'fieldset', 'figcaption'],
	...['figure', 'font', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'hgroup', 'hr', 'i'],
	...['img', 'input', 'ins', 'kbd', 'label', 'legend', 'li', 'main', 'mark', 'marquee', 'menu'],
	...['meter', 'nav', 'ol', 'optgroup', 'option', 'output', 'p', 'picture', 'pre', 'progress', 'q'],
	...['rp', 'rt', 'ruby', 's', 'samp', 'section', 'select', 'small', 'source', 'span', 'strike'],
	...['strong', 'sub', 'summary', 'sup', 'table', 'tbody', 'td', 'textarea', 'tfoot', 'th', 'thead'],
	...['time', 'tr', 'tt', 'u', 'ul', 'var', 'video', 'wbr']
];
/** An `id` becomes a property of `window`, where the app looks for these. */
const LOOKED_FOR = /^(?:__|(?:notesmithCaptures|requestIdleCallback)$)/;
/** Where a `name` does something: it groups radio buttons and `details`. The browser puts images and frames with one on `document`. */
const NAMED = new Set(['button', 'details', 'fieldset', 'input', 'output', 'select', 'textarea']);
/** The icons of the library have only these. */
const SHAPES = ['circle', 'ellipse', 'line', 'path', 'polygon', 'polyline', 'rect'];
const SHAPE_ATTRIBUTES = [
	...['cx', 'cy', 'd', 'fill', 'points', 'r', 'rx', 'ry', 'stroke', 'stroke-linecap'],
	...['stroke-linejoin', 'stroke-width', 'viewBox', 'x', 'x1', 'x2', 'y', 'y1', 'y2']
];

/** What the behaviour and the styles of the page go by. */
const DATA = [
	...['data-callout', 'data-callout-fold', 'data-callout-metadata', 'data-footnote-id'],
	...['data-footref', 'data-heading', 'data-highlight', 'data-href', 'data-task', PART, MARK, AT, HEADING]
];

/** They say how something looks or what it is. What an address does is in `prepare`. */
const ATTRIBUTES = [
	...['abbr', 'align', 'alt', 'aria-label', 'bgcolor', 'border', 'cellpadding', 'cellspacing'],
	...['checked', 'class', 'clear', 'color', 'cols', 'colspan', 'controls', 'controlslist', 'datetime', 'dir'],
	...['disabled', 'face', 'headers', 'height', 'hidden', 'high', 'href', 'id', 'label', 'lang'],
	...['loop', 'low', 'max', 'maxlength', 'min', 'multiple', 'muted', 'name', 'noshade', 'nowrap'],
	...['open', 'optimum', 'placeholder', 'preload', 'readonly', 'required'],
	...['reversed', 'rows', 'rowspan', 'rules', 'scope', 'selected', 'size', 'sizes', 'span', 'src'],
	...['srcset', 'start', 'step', 'style', 'tabindex', 'title', 'type', 'valign', 'value', 'width']
];

/** Links that open another page or program, as in `safe-html.ts` and in the windows of the desktop app. */
const OUTSIDE = ['http', 'https', 'mailto', 'tel', 'sms', 'obsidian', 'notesmith', 'zotero'];

const PAGE: Config = {
	// The only comments are those of `cleanPart`, which takes them out.
	ALLOWED_TAGS: ['#text', '#comment', ...ELEMENTS, 'svg', ...SHAPES],
	ALLOWED_ATTR: [...ATTRIBUTES, ...SHAPE_ATTRIBUTES, ...DATA],
	// Any text, such as `a: b`, which DOMPurify would take for an address. `prepare` checks those that
	// are one, and on a `span` even `src` is only the text of the embed.
	ADD_URI_SAFE_ATTR: [...ATTRIBUTES.filter((name) => name !== 'href'), ...SHAPE_ATTRIBUTES, ...DATA],
	// Those, and addresses without a scheme. For `href`.
	ALLOWED_URI_REGEXP: new RegExp(`^(?:(?:${OUTSIDE.join('|')}):|[^a-z]|[a-z\\d+.-]+(?:[^a-z\\d+.\\-:]|$))`, 'i'),
	ALLOW_DATA_ATTR: false,
	ALLOW_ARIA_ATTR: false,
	// It drops a link to `a-->b`, for those who write the page as text again.
	SAFE_FOR_XML: false,
	// It drops ids such as `title`, which links lead to. `prepare` drops those that the app looks for, and all names but those of fields and places.
	SANITIZE_DOM: false,
	FORCE_BODY: true,
	RETURN_DOM: true
};

const CLASSES = new Set([
	...['audio-embed', 'callout', 'callout-content', 'callout-fold', 'callout-icon', 'callout-title'],
	...['callout-title-inner', 'canvas-embed', 'contains-task-list', 'embed-title'],
	...['external-link', 'file-embed', 'file-embed-icon', 'file-embed-title', 'footnote-backref'],
	...['footnote-link', 'footnote-ref', 'footnotes', 'frontmatter', 'image-embed', 'inline-embed'],
	...['internal-embed', 'internal-link', 'is-checked', 'is-collapsed', 'is-collapsible', 'is-loaded'],
	...['markdown-embed', 'markdown-embed-content', 'markdown-embed-title', PLACE, 'markdown-rendered'],
	...['math', 'math-block', 'math-inline', 'media-embed', 'mermaid', 'mod-empty'],
	...['mod-empty-attachment', 'mod-frontmatter', 'mod-generic', 'mod-ui', 'node-insert-event'],
	...['pdf-embed', 'show-indentation-guide', 'svg-icon', 'tag', 'task-list-item'],
	...['task-list-item-checkbox', 'video-embed']
]);
/** Of code, for its colours, and of icons. */
const CLASS = /^(?:language-\S{1,100}|lucide-[a-z0-9-]{1,50})$/;

/** Not `file`, `image` and `password`. */
const INPUTS = new Set([
	...['button', 'checkbox', 'color', 'date', 'datetime-local', 'email', 'hidden', 'month', 'number'],
	...['radio', 'range', 'reset', 'search', 'submit', 'tel', 'text', 'time', 'url', 'week']
]);

let purifier: DOMPurify | undefined;

function purify(): DOMPurify {
	if (!purifier) {
		purifier = createDOMPurify(window);
		// Without a DOM it would hand the text back as it is.
		if (!purifier.isSupported) throw new Error('This browser cannot show HTML safely.');
		// Reading the rules again for each of some thousand parts takes longer than cleaning them.
		purifier.setConfig(PAGE);
	}
	return purifier;
}

/** What is too much, or not as the library writes it. The rest of the sentence "…, because". */
class TooMuch extends Error {}

/** Reads the answer of the daemon, and stops as soon as it is too long. */
export async function readPage(response: Response, limits = LIMITS): Promise<PageAnswer> {
	const count = new AnswerCount(limits);
	const reader = response.body?.getReader();
	const pieces: string[] = [];
	const decoder = new TextDecoder('utf-8', { fatal: true });
	const pause = pauses();
	const read = (bytes: Uint8Array) => {
		count.add(bytes);
		pieces.push(decoder.decode(bytes, { stream: true }));
	};
	try {
		if (reader) {
			for (let next = await reader.read(); !next.done; next = await reader.read()) {
				read(next.value);
				await pause();
			}
		} else {
			read(new Uint8Array(await response.arrayBuffer()));
		}
		pieces.push(decoder.decode());
		await pause(true);
		return pageAnswer(JSON.parse(pieces.join('')), limits);
	} catch (cause) {
		await reader?.cancel().catch(() => {});
		if (cause instanceof TooMuch) return { refused: cause.message };
		throw cause;
	}
}

/**
 * Counts what `JSON.parse` would make, before it does: 32 MiB of `[],[],` are ten million lists. In a good
 * answer nearly all bytes are in texts.
 */
class AnswerCount {
	private bytes = 0;
	private values = 0;
	private isText = false;
	private isEscaped = false;
	private readonly most: number;

	constructor(private readonly limits: typeof LIMITS) {
		// A part and a heading have three values and a task has five.
		this.most = 4 * limits.parts + 6 * limits.tasks + 4 * limits.headings + 100;
	}

	add(bytes: Uint8Array) {
		this.bytes += bytes.length;
		if (this.bytes > this.limits.bytes) throw new TooMuch('it is too large');
		for (const byte of bytes) {
			if (this.isEscaped) this.isEscaped = false;
			else if (byte === 0x22) this.isText = !this.isText;
			else if (this.isText) this.isEscaped = byte === 0x5c;
			// `,`, `[` and `{`.
			else if (byte === 0x2c || byte === 0x5b || byte === 0x7b) this.values += 1;
		}
		if (this.values > this.most) throw new TooMuch('it has too many parts');
	}
}

/** Whether it is an answer at all, whoever sent it. */
function pageAnswer(value: unknown, limits: typeof LIMITS): PageAnswer {
	const answer = Object(value) as Record<string, unknown>;
	if (typeof answer.refused === 'string') return { refused: answer.refused.slice(0, 200) };
	const { parts, key, hash, tasks } = answer;
	const isPart = (it: unknown) => {
		const { file, frame, html } = Object(it) as Record<string, unknown>;
		return [file, frame, html].every((text) => typeof text === 'string');
	};
	const isTask = (it: unknown) => {
		const { mark, hash, alike, status_char, group } = Object(it) as Record<string, unknown>;
		return (
			[mark, alike].every((number) => Number.isSafeInteger(number)) &&
			[hash, status_char].every((text) => typeof text === 'string') &&
			(group === 'open' || group === 'done')
		);
	};
	const isHeading = (it: unknown) => {
		const { mark, level, text } = Object(it) as Record<string, unknown>;
		return Number.isSafeInteger(mark) && [1, 2, 3, 4, 5, 6].includes(level as number) && typeof text === 'string';
	};
	const { headings = [], hit } = answer;
	const isAnswer =
		typeof key === 'string' &&
		typeof hash === 'string' &&
		Array.isArray(parts) &&
		Array.isArray(tasks) &&
		parts.length > 0 &&
		parts.every(isPart) &&
		tasks.every(isTask) &&
		Array.isArray(headings) &&
		headings.every(isHeading);
	if (!isAnswer) throw new Error('The daemon sent no page.');
	if (parts.length > limits.parts) throw new TooMuch('it has too many embedded notes');
	if (tasks.length > limits.tasks) throw new TooMuch('it has too many tasks');
	const { before } = Object(hit) as Record<string, unknown>;
	const found = hit ? { hit: { before: Number.isSafeInteger(before) ? (before as number) : null } } : {};
	return { parts, key, hash, tasks, headings: headings.slice(0, limits.headings), ...found };
}

/** Whether both show the same, wherever the reader wants to be. The key is another one in each answer. */
export function samePage(one: PageAnswer, other: PageAnswer): boolean {
	if ('refused' in one || 'refused' in other) return 'refused' in one && 'refused' in other && one.refused === other.refused;
	const withoutKey = ({ key }: { key: string }, text: string) => (key ? text.replace(` ${AT}="${key}"`, '').replaceAll(key, '') : text);
	const isSamePart = (part: PagePart, at: number) => {
		const { file, frame, html } = other.parts[at];
		return part.file === file && part.frame === frame && withoutKey(one, part.html) === withoutKey(other, html);
	};
	const sameTasks = JSON.stringify(one.tasks) === JSON.stringify(other.tasks);
	return one.hash === other.hash && one.parts.length === other.parts.length && sameTasks && one.parts.every(isSamePart);
}

/** How much text of a note that is no page is shown before a button for more. */
const MOST_SOURCE = 4_000_000;
/** A page that is ready within this time is shown at once, */
const FIRST = 150;
/** or if it is not more work than this, which takes about that long to lay out: a node is one, and so are 150 letters. */
const LARGE = 10_000;
/** An element with no more in it can have `dir="auto"`. */
const SMALL = 100;
/** The browser lays out so much at once, if it can be split: a node is one, and so are 40 letters. */
const POUR = 10_000;
/** And so much if it takes the place of another page: the reader is to see no gap. */
const AT_ONCE = 40_000;

/**
 * Puts the page into an element. One that is refused, or that is too much for the browser, shows the
 * `source` of the note. Images, sound and films of `vault` are loaded from the daemon.
 *
 * What was in the element stays until the start of the page is ready. When this is done, all of it is there, and
 * its boxes can be clicked. `signal` stops it, with an `AbortError`: another page is to be shown in the element.
 */
export async function showPage(
	element: Element,
	answer: PageAnswer,
	{ vault, source, limits = LIMITS, signal, dress, again, poured }: ShowOptions
): Promise<ShownPage> {
	const shown: ShownPage = { tasks: new WeakMap(), files: new WeakMap(), place: null, headings: new Map() };
	try {
		if ('refused' in answer) throw new TooMuch(answer.refused);
		await new PageBuilder(answer, element, mediaAddress(vault), limits, shown, signal, dress, again, poured).build();
	} catch (cause) {
		if (!(cause instanceof TooMuch)) throw cause;
		const why = document.createElement('p');
		const strong = document.createElement('strong');
		strong.textContent = `This note is shown as text, because ${cause.message}.`;
		why.append(strong);
		const change = () => element.replaceChildren(why);
		if (again) again.swap(change);
		else change();
		await showSource(element, source, limits, signal);
	}
	return shown;
}

/**
 * Shows a text as it is, stretch by stretch. After a very long part of it there is a button for more.
 *
 * The browser lays out each stretch for itself. Together they have the text as it is, also when it is copied.
 */
async function showSource(element: Element, source: string, limits: typeof LIMITS, signal?: AbortSignal): Promise<void> {
	const text = document.createElement('pre');
	text.className = 'note-source';
	text.addEventListener('copy', copyAsItIs);
	const more = document.createElement('button');
	more.type = 'button';
	more.textContent = 'Show more';
	element.append(text);
	const pause = pauses(signal);
	let at = 0;
	const show = async () => {
		more.remove();
		let work = 0;
		const start = at;
		while (at < source.length) {
			if (at - start >= MOST_SOURCE || work >= limits.work) {
				element.append(more);
				return;
			}
			const block = document.createElement('div');
			let own = 0;
			const from = at;
			while (at < source.length && own < POUR) {
				const end = source.indexOf('\n', at);
				// A line that is a lot of work comes in stretches, too. The rest of it is the next one.
				const [[, next, cost]] = stretches(source, at, end < 0 ? source.length : end + 1, POUR);
				[at, own] = [next, own + cost];
			}
			work += own;
			block.textContent = source.slice(from, at);
			text.append(block);
			// Now, or the browser would do it for some of them together.
			element.getBoundingClientRect();
			await pause(true);
		}
	};
	more.addEventListener('click', () => {
		show().catch((cause) => {
			if (!signal?.aborted) throw cause;
		});
	});
	await show();
}

/** A browser would write a line break after each of the blocks. */
function copyAsItIs(event: Event) {
	const { clipboardData, currentTarget } = event as ClipboardEvent;
	const selection = getSelection();
	const range = selection?.rangeCount ? selection.getRangeAt(0) : null;
	if (!clipboardData || !range || !(currentTarget as Node).contains(range.commonAncestorContainer)) return;
	clipboardData.setData('text/plain', range.toString());
	event.preventDefault();
}

export interface ShowOptions {
	vault: string;
	source: string;
	limits?: typeof LIMITS;
	signal?: AbortSignal;
	/** Gets each piece of the page before it is shown, with what is known of it by then. */
	dress?: (nodes: DocumentFragment, shown: ShownPage, pause: () => Promise<void>) => Promise<void> | void;
	/** Another stretch of the page can be seen, if the element had none before. */
	poured?: () => void;
	/** The element has a page already. It stays until the new one is complete. */
	again?: null | {
		/** Does the last things to the page, which is not shown yet. */
		ready: (nodes: DocumentFragment, shown: ShownPage, pause: () => Promise<void>) => Promise<void>;
		/** Runs what changes the element. A large page needs several changes. */
		swap: (change: () => void) => void;
	};
}

/** A placeholder, and how deep it is in its part. */
type Asked = { span: Element; value: string; depth: number };
type Cleaned = {
	body: Element;
	asked: Asked[];
	marked: [Element, string][];
	/** Those with a place, and what they say. */
	placed: [Element, string][];
	headings: [Element, string][];
	depth: number;
	nodes: number;
	/** The elements that go on from the piece before, each in the one before, and those that go on in the next piece. */
	starts: Element[];
	ends: Element[];
};

class PageBuilder {
	/** What the browser made. How much it will be is known before. */
	private made = 0;
	private players = 0;
	private gradients = 0;
	/** The same with the length of the text, see `LARGE`. */
	private work = 0;
	private readonly pieces = new Map<string, Piece[]>();
	private readonly used = new Set<number>();
	private readonly start = performance.now();
	private readonly pause: ReturnType<typeof pauses>;
	private isShown = false;
	/** What goes by the direction of its text. With `dir="auto"`, browsers look at all of the text for each change in it. */
	private autos: HTMLElement[] = [];
	/** The new page, if there is one already. */
	private readonly complete = document.createDocumentFragment();
	/** How much more is laid out at once. */
	private room = POUR;
	private readonly cost: LayoutCost;
	/** Whether the letters of what came before are not moved nearer to one another. */
	private isApart = false;
	/** The one that is in no element, at the end of what is shown. */
	private readonly line: Line = { isOpen: false, last: null };
	/** What its count says about some of the nodes. */
	private readonly works = new Map<Node, number>();

	constructor(
		private readonly answer: Extract<PageAnswer, { parts: unknown }>,
		private readonly element: Element,
		private readonly address: MediaAddress,
		private readonly limits: typeof LIMITS,
		private readonly shown: ShownPage,
		private readonly signal: AbortSignal | undefined,
		private readonly dress: ShowOptions['dress'],
		private readonly again: ShowOptions['again'],
		private readonly poured: ShowOptions['poured'],
		/** For names, as the app has some too. */
		private readonly prefix = `note-${(pages += 1)}-`
	) {
		this.pause = pauses(signal);
		this.cost = new LayoutCost(limits.block, limits.work, (what) => {
			throw new TooMuch(what === 'page' ? 'it takes too long to lay it out' : `one of its ${what}s is too large`);
		});
	}

	async build() {
		// The answer was read right before.
		await this.pause(true);
		await this.look();
		const holder = document.createElement('div');
		const marked: [Element, string][] = [];
		let shownWork = 0;
		const showIfDue = async (end: Element | null) => {
			// The browser lays out what is new. If that is a part of all, the sum stays in proportion.
			const more = this.work - shownWork;
			const isDue = more > LARGE || performance.now() - this.start > FIRST;
			if (!isDue || more <= shownWork / 8) return;
			await this.show(holder, end);
			shownWork = this.work;
		};
		await this.read(this.answer.parts[0].html, holder, async (piece, open) => {
			marked.push(...piece.marked);
			this.shown.place ??= piece.placed.find(([, key]) => key === this.answer.key)?.[0] ?? null;
			for (const [element, value] of piece.headings) {
				const mark = this.number(value);
				// Of a footnote that is there twice, the first.
				if (mark !== null && !this.shown.headings.has(mark)) this.shown.headings.set(mark, element);
			}
			for (const [at, asked] of piece.asked.entries()) {
				// A few letters can ask for many large parts.
				if (at > 0) await showIfDue(childWith(holder, asked.span));
				await this.fill([asked], 0, 0);
			}
			if (open) await showIfDue(open[0]?.parentElement === holder ? open[0] : null);
			else await this.show(holder, null);
		});
		this.findTasks(marked);
		if (this.again) {
			await this.again.ready(this.complete, this.shown, this.pause);
			this.signal?.throwIfAborted();
			this.room = AT_ONCE;
			await this.pour(this.complete);
		}
	}

	/** Moves what is ready into the page, up to an element that is not complete. */
	private async show(holder: Element, end: Element | null) {
		this.signal?.throwIfAborted();
		// The holder can have too many for one call.
		const nodes = document.createDocumentFragment();
		while (holder.firstChild && holder.firstChild !== end) nodes.append(holder.firstChild);
		limitColumns(nodes, this.limits.columns);
		await this.dress?.(nodes, this.shown, this.pause);
		await partLongLines(nodes, this.pause, this.line);
		for (const [node, work] of await this.cost.count(nodes, this.pause)) this.works.set(node, work);
		for (const element of this.cost.tooSlow.splice(0)) removeColumns(element);
		if (this.cost.hasSlowLetters) {
			// What came before was not known to be a part of so much.
			if (!this.isApart) for (const before of this.isShown ? [this.element, this.complete] : [this.complete]) keepApart(before);
			this.isApart = true;
			keepApart(nodes);
		}
		// Backwards, as those that are in others are skipped there.
		for (const element of this.autos.reverse()) {
			if (!nodes.contains(element)) continue;
			element.dir = element.getElementsByTagName('*')[SMALL] ? directionOf(element) : 'auto';
		}
		this.autos = this.autos.reverse().filter((element) => !element.dir);
		if (this.again) this.complete.append(nodes);
		else await this.pour(nodes);
	}

	/** Puts nodes at the end of the page. The first ones take the place of what was there. */
	private async pour(nodes: DocumentFragment) {
		const rests: Rest[] = [{ nodes, into: this.element }];
		for (let rest = rests.pop(); rest; rest = rests.pop()) {
			const later = splitOff(rest.nodes, this.room, this.works);
			this.room = later.room;
			for (const { nodes, into } of later.rests) rests.push({ nodes, into: into ?? rest.into });
			const change = () => {
				if (!this.isShown) this.element.replaceChildren();
				this.element.toggleAttribute('data-slow-letters', this.cost.hasSlowLetters);
				this.isShown = true;
				rest.into.append(rest.nodes);
			};
			if (this.again) this.again.swap(change);
			else {
				change();
				this.poured?.();
			}
			if (this.room > 0) continue;
			// Now, or the browser would do it for some of them together.
			this.element.getBoundingClientRect();
			this.room = POUR;
			await this.pause(true);
		}
	}

	/** Looks at the text of all parts that are asked for, before the browser reads any. */
	private async look() {
		const seen = new Set([0]);
		let nodes = 0;
		// A set also gives what is added on the way.
		for (const number of seen) {
			const { frame, html } = this.answer.parts[number];
			for (const text of number === 0 ? [html] : [frame, html]) {
				if (!this.pieces.has(text)) this.pieces.set(text, piecesOf(text, this.limits));
				for (const piece of this.pieces.get(text)!) nodes += piece.nodes;
				if (nodes > this.limits.nodes) throw new TooMuch('it has too many elements');
				await this.pause();
			}
			for (const [, value] of html.matchAll(ASKED)) {
				const other = this.number(value);
				if (other !== null && other > number && other < this.answer.parts.length) seen.add(other);
			}
		}
	}

	/** Reads a text piece by piece into an element. `each` gets what is new, and which elements go on, if there is more. */
	private async read(
		html: string,
		into: Element,
		each: (piece: Cleaned, open: Element[] | undefined) => Promise<void> | void
	): Promise<number> {
		const pieces = this.pieces.get(html) ?? [];
		let deepest = 0;
		let open: Element[] = [];
		for (let at = 0; at < pieces.length; ) {
			const { cleaned, next } = await this.clean(html, pieces, at);
			at = next;
			for (const element of cleaned.body.querySelectorAll<HTMLElement>('[dir="auto"]')) {
				element.removeAttribute('dir');
				// The others are only there once more.
				if (cleaned.starts.includes(element)) continue;
				this.autos.push(element);
				autos.add(element);
			}
			this.made += cleaned.nodes;
			this.work += cleaned.nodes + cleaned.length / 150;
			// Not reached if `piecesOf` counts right.
			if (this.made > 2 * this.limits.nodes) throw new TooMuch('it has too many elements');
			deepest = Math.max(deepest, cleaned.depth);
			if (deepest > this.limits.depth) throw new TooMuch('its elements are nested too deeply');
			this.limitPlayers(cleaned.body);
			this.limitGradients(cleaned.body);
			open = goOn(into, cleaned, open);
			await each(cleaned, at < pieces.length ? open : undefined);
		}
		return deepest;
	}

	/**
	 * Cleans the piece at `at`. Where the browser has other elements open than the text says, as it repairs what is in the
	 * wrong place, the next piece would go on elsewhere. Then the two are read together.
	 */
	private async clean(
		html: string,
		pieces: Piece[],
		at: number
	): Promise<{ cleaned: Cleaned & { length: number }; next: number }> {
		const { from, open } = pieces[at];
		let nodes = 0;
		for (let count = 1; nodes <= MOST_TOGETHER; count *= 2) {
			await this.pause();
			const next = Math.min(at + count, pieces.length);
			const { to, goesOn } = pieces[next - 1];
			const text = pieceHtml(html, { from, to, open, goesOn });
			const cleaned = cleanPart(text, this.address, this.prefix);
			nodes = cleaned.nodes;
			const result = { cleaned: { ...cleaned, length: text.length }, next };
			// After the last one nothing goes on, whatever is open there.
			if (next === pieces.length) return result;
			// What the next piece starts with has to be the same, also in its attributes.
			const { starts } = cleanPart(pieceHtml(html, { from: to, to, open: goesOn, goesOn }), this.address, this.prefix);
			const names = goesOn.map(nameOf).filter((name) => name !== 'slot');
			const isSame = (element: Element, at: number) =>
				element.localName === names[at] && !!starts[at]?.cloneNode().isEqualNode(element.cloneNode());
			if (cleaned.ends.length === names.length && cleaned.ends.every(isSame)) return result;
		}
		throw new TooMuch('its HTML is not well formed');
	}

	private limitPlayers(body: Element) {
		for (const player of body.querySelectorAll('audio, video')) {
			this.players += 1;
			if (this.players > this.limits.players) player.replaceWith(nameOfFile(player.getAttribute('src') ?? ''));
		}
	}

	/** A gradient is painted again for each that lies over another one. Behind the last that is allowed, an element has its other styles only. */
	private limitGradients(body: Element) {
		for (const element of body.querySelectorAll('[style*="gradient(" i]')) {
			const declarations = element.getAttribute('style')!.split('; ');
			const others = declarations.filter((it) => {
				const found = it.match(/(?:repeating-)?(?:linear|radial|conic)-gradient\(/gi) ?? [];
				if (found.length === 0) return true;
				// One that repeats or is small is painted many times. The `/` before a size is not in a bracket.
				let plain = it;
				for (let depth = 0; depth < 4; depth++) plain = plain.replace(/\([^()]*\)/g, '');
				const isMany = plain.includes('/') || found.some((it) => /^repeating-/i.test(it));
				this.gradients += found.length * (isMany ? 100 : 10) + it.split(',').length;
				return this.gradients <= this.limits.gradients;
			});
			if (others.length > 0) element.setAttribute('style', others.join('; '));
			else element.removeAttribute('style');
		}
	}

	/** Puts the parts that are asked for into their places. The others cost nothing. */
	private async fill(asked: Asked[], number: number, above: number) {
		for (const { span, value, depth } of asked) {
			const other = this.number(value);
			// Otherwise one could be in itself. What asks for a part that is not there stays empty.
			if (other === null || other <= number || this.used.has(other)) continue;
			if (other >= this.answer.parts.length || span.localName !== 'span') continue;
			if (span.firstChild) continue;
			this.used.add(other);
			const { file, frame, html } = this.answer.parts[other];
			const around = document.createElement('div');
			const aroundDepth = await this.read(frame, around, () => {});
			const place = around.querySelector(`.${PLACE}`);
			// The card of a file has nothing but the frame.
			if (place ? place.firstChild : html !== '') continue;
			const content = document.createElement('div');
			const inner: Asked[] = [];
			const contentDepth = await this.read(html, content, (piece) => void inner.push(...piece.asked));
			const inside = above + depth + depthOf(place, around);
			if (Math.max(inside + contentDepth, above + depth + aroundDepth) > this.limits.depth) {
				showAsLink(span);
				continue;
			}
			if (place) move(content, place);
			move(around, span);
			this.shown.files.set(span, file);
			await this.fill(inner, other, inside);
		}
	}

	/** Only a box that is on the page once is known to be that task. */
	private findTasks(marked: [Element, string][]) {
		const count = <T>(all: T[]) => {
			const counts = new Map<T, number>();
			for (const one of all) counts.set(one, (counts.get(one) ?? 0) + 1);
			return counts;
		};
		const boxes = marked.map(([element, value]) => ({ element, mark: this.number(value) }));
		const onPage = count(boxes.map(({ mark }) => mark));
		const inAnswer = count(this.answer.tasks.map(({ mark }) => mark));
		const tasks = new Map(this.answer.tasks.map((task) => [task.mark, task]));
		for (const { element, mark } of boxes) {
			const task = mark === null ? undefined : tasks.get(mark);
			if (!task || onPage.get(mark) !== 1 || inAnswer.get(task.mark) !== 1) continue;
			if (element.localName !== 'input' || element.getAttribute('type') !== 'checkbox') continue;
			this.shown.tasks.set(element, task);
			element.removeAttribute('disabled');
		}
	}

	/** What is after the key, if it is the one of this answer. */
	private number(value: string): number | null {
		const { key } = this.answer;
		if (!key || !value.startsWith(`${key} `)) return null;
		const number = value.slice(key.length + 1);
		return /^\d{1,15}$/.test(number) ? Number(number) : null;
	}
}

/** Those that are in too many others with columns have none of their own, also across notes that are embedded. */
function limitColumns(nodes: DocumentFragment, most: number) {
	const around: Element[] = [];
	for (const element of nodes.querySelectorAll('[style*="column" i]')) {
		if (!hasColumns(element)) continue;
		while (around.length > 0 && !around[around.length - 1].contains(element)) around.pop();
		if (around.length < most) around.push(element);
		else removeColumns(element);
	}
}

/** For the rule on `data-slow-letters` in `note.css`. An `!important` of the note would win against it, and the last one in an element does. */
function keepApart(nodes: ParentNode) {
	for (const element of nodes.querySelectorAll('[style*="font" i]')) {
		const style = element.getAttribute('style')!;
		if (/!\s*important/i.test(style)) element.setAttribute('style', `${style}; font-kerning: none !important`);
	}
}

function removeColumns(element: Element) {
	const others = element
		.getAttribute('style')!
		.split('; ')
		.filter((it) => !/^column(?:s|-count)\s*:/i.test(it));
	if (others.length > 0) element.setAttribute('style', others.join('; '));
	else element.removeAttribute('style');
}

/**
 * Adds a piece. What is in its `starts` goes into the elements that were `open` at the end of the piece before: those are the
 * same ones, also if the cleaning has removed them. The result is what is open now.
 */
function goOn(into: Element, { body, starts, ends }: Cleaned, open: Element[]): Element[] {
	const pairs = [[body, into], ...starts.map((element, at) => [element, open[at]])];
	for (const [at, [from, to]] of pairs.entries()) {
		const [start, last] = pairs[at + 1] ?? [];
		if (start?.parentNode === from) {
			// The browser moves what cannot be in a table to the place before it.
			while (last.parentNode === to && from.firstChild !== start) to.insertBefore(from.firstChild!, last);
			start.remove();
		}
		move(from, to);
	}
	return ends.map((element) => open[starts.indexOf(element)] ?? element);
}

/** The end of what is in an element, which is put there later. Without `into` that is the one of the whole. */
type Rest<Into = Element> = { nodes: DocumentFragment; into: Into };

/**
 * Takes away what is more than `room`, if the browser can lay out the rest without it: it goes on in the same elements
 * later. The last of the rests comes first. The browser would lay out a long list for seconds.
 */
function splitOff(
	nodes: DocumentFragment,
	room: number,
	works: Map<Node, number>
): { rests: Rest<Element | undefined>[]; room: number } {
	const walker = document.createTreeWalker(nodes, NodeFilter.SHOW_ALL);
	const rests: Rest<Element | undefined>[] = [];
	let whole: Node | null = null;
	for (let node = walker.nextNode(); node; node = walker.nextNode()) {
		if (whole && !whole.contains(node)) whole = null;
		if (!whole && room <= 0 && node !== nodes.firstChild) {
			for (let first: Node | null = node, parent = node.parentNode; parent; ) {
				if (first) {
					const nodes = document.createDocumentFragment();
					while (first) {
						const next: Node | null = first.nextSibling;
						nodes.append(first);
						first = next;
					}
					rests.unshift({ nodes, into: parent instanceof Element ? parent : undefined });
				}
				[first, parent] = [parent.nextSibling, parent.parentNode];
			}
			return { rests, room };
		}
		const name = node.nodeName.toLowerCase();
		room -= works.get(node) ?? (node instanceof Text ? 1 + node.length / LETTERS : (HEAVY.get(name) ?? 1));
		if (WHOLE.has(name) || name === 'table') whole ??= node;
	}
	return { rests, room };
}

/** That of the first letter that has one, as for `dir="auto"`. */
function directionOf(element: Element): 'ltr' | 'rtl' {
	const walker = document.createTreeWalker(element, NodeFilter.SHOW_ALL, (node) =>
		node instanceof Element && node.hasAttribute('dir') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT
	);
	while (walker.nextNode()) {
		const { nodeType, nodeValue } = walker.currentNode;
		const direction = nodeType === Node.TEXT_NODE && directionOfText(nodeValue!);
		if (direction) return direction;
	}
	return 'ltr';
}

/** The address can have a proof after the path. */
function nameOfFile(address: string): string {
	const name = address.replace(/[?#].*$/s, '').split('/').pop()!;
	try {
		return decodeURIComponent(name);
	} catch {
		return name;
	}
}

/** The child of `element` that `inner` is in. */
function childWith(element: Element, inner: Element): Element | null {
	let child: Element | null = inner;
	while (child && child.parentElement !== element) child = child.parentElement;
	return child;
}

/** The name of the note as a link to it, for what is too deep. */
function showAsLink(span: Element) {
	const target = span.getAttribute('src') ?? '';
	const link = span.ownerDocument.createElement('a');
	link.className = 'internal-link';
	link.setAttribute('data-href', target);
	link.textContent = span.getAttribute('alt') || target;
	span.append(link);
}

function move(from: Element, to: Element) {
	// All at once: for each change, WebKit looks at all that is in an element with `dir="auto"`. As arguments they can be too many.
	const nodes = to.ownerDocument.createDocumentFragment();
	while (from.firstChild) nodes.append(from.firstChild);
	to.append(nodes);
}

function depthOf(element: Element | null, root: Element): number {
	let depth = 0;
	for (let it = element; it && it !== root; it = it.parentElement) depth += 1;
	return depth;
}

const TAG = /<(\/?)([a-z][a-z0-9]*)/y;
const ATTRIBUTE = / [a-zA-Z][a-zA-Z0-9:._-]*(?:="[^"<]*")?/y;
const VOID = new Set(['br', 'col', 'hr', 'img', 'input', 'source', 'wbr']);
/** If one is open where its block ends, a browser starts it again in the next, each time. */
const FORMATTING = new Set([
	...['a', 'b', 'big', 'code', 'em', 'font', 'i', 'nobr', 's', 'small', 'strike', 'strong', 'tt', 'u']
]);

const ASKED = new RegExp(`${PART}="([^"]*)"`, 'g');
/** An element takes longer to remove the more of these it is in. */
const LISTS = new Set(['menu', 'ol', 'ul']);
/** The library writes a `slot`, which is not kept but what is in it. No piece starts in what is read in another way, or not known. */
const SPLIT = new Set(['slot', ...ELEMENTS.filter((name) => !WHOLE.has(name))]);

/** A stretch of a text that the browser reads at once. */
export type Piece = {
	from: number;
	to: number;
	/** About how many nodes the browser makes of it. */
	nodes: number;
	/** The tags of the elements of the piece before that go on here, */
	open: readonly string[];
	/** and of those that go on in the next one. */
	goesOn: readonly string[];
};
/** Text is less work. */
const PIECE_LENGTH = 128 * 1024;
/** So many nodes are read at once if there is no place to part them, */
const MOST_TOGETHER = 3000;
/** or so many as they are counted before. */
const MOST_COUNTED = 15_000;
/** For the tags that start again in the next piece. */
const MOST_AGAIN = 64 * 1024;

const nameOf = (tag: string) => /^<([a-z0-9]+)/.exec(tag)![1];

/** In the comments around it, the elements before it and after it are open. */
export function pieceHtml(html: string, { from, to, open, goesOn }: Omit<Piece, 'nodes'>): string {
	const ends = goesOn.map((tag) => `</${nameOf(tag)}>`).reverse();
	return [...open, `<!--${START}-->`, html.slice(from, to), `<!--${END}-->`, ...ends].join('');
}
const [START, END] = ['start', 'end'];

/**
 * Takes the text apart so that the browser can read it piece by piece. An element that goes on in the next piece ends in this
 * one and starts again there, with its attributes: what the cleaning and the browser do can depend on them.
 *
 * The HTML has to be written as `notesmith-ofm` does: each `<` starts a tag, and each element has its end,
 * in the right order. Other text can take a browser minutes, and ways around filters use what it repairs.
 */
export function piecesOf(html: string, limits = LIMITS): Piece[] {
	const pieces: Piece[] = [];
	const open: { name: string; tag: string; from: number }[] = [];
	/** How long the tags of these are. */
	let again = 0;
	let [formatting, whole, lists, tables] = [0, 0, 0, 0];
	/** Of what is laid out at once, see `LIMITS`. */
	let block = 0;
	/** For each element that is open, the items of a list that are in it. */
	const items = [0];
	/** Of the pieces before, and of this one. */
	let [before, nodes] = [0, 1];
	let goesOn: readonly string[] = [];
	let start = 0;
	const end = (at: number) => {
		const next = open.map(({ tag }) => tag);
		pieces.push({ from: start, to: at, nodes, open: goesOn, goesOn: next });
		before += nodes;
		// The browser makes those that go on once more.
		[start, goesOn, nodes] = [at, next, 1 + open.length];
	};
	/** So many elements are open around an `a` that has another one in it. That ends the first, so the browser has to read all of it together. */
	let together = Infinity;
	const join = (from: number) => {
		for (let last = pieces.at(-1); last && last.to > from; last = pieces.at(-1)) {
			pieces.pop();
			before -= last.nodes;
			nodes += last.nodes;
			[start, goesOn] = [last.from, last.open];
			if (nodes > MOST_COUNTED) throw new TooMuch('its HTML is not well formed');
		}
	};
	const addText = (from: number, isInCell = false) => {
		const next = html.indexOf('<', from);
		const to = next < 0 ? html.length : next;
		// A cell and its text are one, and what is between the rows is nothing.
		const isMore = !isInCell && to > from + (html[from] === '\n' ? 1 : 0);
		// Only a first look: letters can be written as codes, and some are more work than others.
		block += (isMore ? 1 : 0) + (to - from) / LETTERS / 5;
		if (block <= limits.block) return;
		throw new TooMuch(tables > 0 ? 'one of its tables is too large' : 'one of its blocks is too large');
	};
	addText(0);
	for (let at = html.indexOf('<'); at >= 0; at = html.indexOf('<', at)) {
		TAG.lastIndex = at;
		const tag = TAG.exec(html);
		if (!tag) throw new TooMuch('its HTML is not well formed');
		const [{ length }, slash, name] = tag;
		const isStart = !slash && !VOID.has(name);
		const isCell = !slash && (name === 'td' || name === 'th');
		at += length;
		if (tables === 0 && whole === 0 && BLOCKS.has(name)) block = 0;
		if (slash) {
			const last = open.pop();
			if (last?.name !== name) throw new TooMuch('its HTML is not well formed');
			again -= last.tag.length;
			if (open.length <= together) together = Infinity;
			items.pop();
			if (FORMATTING.has(name)) formatting -= 1;
			if (!SPLIT.has(name)) whole -= 1;
			if (LISTS.has(name)) lists -= 1;
			if (name === 'table') tables -= 1;
		} else {
			let letters = 0;
			for (let count = 0; ; count += 1) {
				ATTRIBUTE.lastIndex = at;
				if (!ATTRIBUTE.test(html)) break;
				if (count >= limits.attributes) throw new TooMuch('an element has too many attributes');
				// Some are shown as text. Pictures can be in the page as a long `data:`.
				if (!html.startsWith(' src=', at)) letters += ATTRIBUTE.lastIndex - at;
				at = ATTRIBUTE.lastIndex;
			}
			if (name === 'li' && ++items[items.length - 1] > limits.items) throw new TooMuch('one of its lists is too long');
			if (!VOID.has(name)) {
				const outer = name === 'a' && together === Infinity ? open.findIndex((it) => it.name === 'a') : -1;
				if (outer >= 0) {
					together = outer;
					join(open[outer].from);
				}
				open.push({ name, tag: html.slice(tag.index, at + 1), from: tag.index });
				again += at + 1 - tag.index;
				items.push(0);
				if (open.length > limits.depth) throw new TooMuch('its elements are nested too deeply');
				if (FORMATTING.has(name)) formatting += 1;
				if (!SPLIT.has(name)) whole += 1;
				if (LISTS.has(name)) lists += 1;
				if (name === 'table') tables += 1;
			}
			const isCheckbox = name === 'input' && html.slice(tag.index, at).includes(' type="checkbox"');
			const work = isCheckbox ? 1 : (HEAVY.get(name) ?? 1);
			nodes += work + (lists >> 4);
			block += (isCell ? 1 : work) + letters / LETTERS;
		}
		if (html[at] !== '>') throw new TooMuch('its HTML is not well formed');
		at += 1;
		if (at < html.length && html[at] !== '<') nodes += 1;
		addText(at, isCell);
		nodes += formatting;
		if (before + nodes > limits.nodes) throw new TooMuch('it has too many elements');
		// At least as much is new as is only there once more.
		const isLarge = nodes - goesOn.length > Math.max(limits.piece, open.length) || at - start > PIECE_LENGTH;
		// The first line break in a `pre` is not read. And a part is only put where nothing is.
		if (!isLarge || whole > 0 || isStart || at === html.length) continue;
		if (again <= MOST_AGAIN && together === Infinity) end(at);
		else if (nodes > MOST_COUNTED) throw new TooMuch('its HTML is not well formed');
	}
	if (open.length > 0) throw new TooMuch('its HTML is not well formed');
	end(html.length);
	return pieces;
}

/** Where a page loads a file from, or `null`. `isOwn` if that is the daemon. */
type MediaAddress = (
	value: string,
	kind: 'image' | 'audio' | 'video'
) => { url: string; isOwn: boolean } | null;

/**
 * From the web as in Obsidian, or a file of this vault. Any other address of the daemon or of the app
 * would be a request that a note has written and that has the rights of the app.
 */
export function mediaAddress(vault: string): MediaAddress {
	const files = new URL(`${API_BASE}/api/v/${encodeURIComponent(vault)}/file/`, location.href);
	return (value, kind) => {
		const address = value.trim();
		if (/^data:/i.test(address)) {
			const isKind = new RegExp(`^data:${kind}/[\\w.+-]+[;,]`, 'i').test(address);
			return isKind ? { url: address, isOwn: false } : null;
		}
		// The library gives a path without a host.
		const isPath = /^\/(?![/\\])/.test(address);
		const whole = isPath ? new URL(API_BASE + address, location.href).href : address;
		// `//host` and `https:host` depend on the scheme of the page.
		if (!/^https?:\/\//i.test(whole) || !URL.canParse(whole)) return null;
		const url = new URL(whole);
		if (url.origin === files.origin || url.origin === location.origin) {
			const isFile = url.origin === files.origin && url.pathname.startsWith(files.pathname);
			return isFile && !url.username ? { url: url.href, isOwn: true } : null;
		}
		return { url: url.href, isOwn: false };
	};
}

/** So many were shown. */
let pages = 0;

/**
 * Reads and cleans one part, in a document of its own, in which nothing loads. The marks of parts and tasks are taken off
 * and handed over.
 */
export function cleanPart(html: string, address: MediaAddress, prefix = 'note-'): Cleaned {
	const body = purify().sanitize(html, PAGE) as unknown as HTMLElement;
	const { starts, ends } = takeBorders(body);
	// The app has a button of its own, and properties are not to be found on the page.
	// This document has no doctype, so that a selector would find `Frontmatter` too, which a note can have.
	for (const element of body.querySelectorAll(`button[class], [class*="frontmatter"], svg :not(${SHAPES.join()})`)) {
		const has = (name: string) => element.classList.contains(name);
		const isButton = element.localName === 'button' && has('copy-code-button');
		if (isButton || has('frontmatter') || element.closest('svg')) element.remove();
	}

	const cleaned: Cleaned = { body, asked: [], marked: [], placed: [], headings: [], depth: 0, nodes: 0, starts, ends };
	const walker = body.ownerDocument.createTreeWalker(body, NodeFilter.SHOW_ALL);
	let depth = 0;
	for (;;) {
		if (walker.firstChild()) {
			depth += 1;
		} else {
			while (depth > 0 && !walker.nextSibling()) {
				walker.parentNode();
				depth -= 1;
			}
			if (depth === 0) break;
		}
		cleaned.nodes += 1;
		const element = walker.currentNode;
		if (!(element instanceof Element)) continue;
		cleaned.depth = Math.max(cleaned.depth, depth);
		const part = take(element, PART);
		// Those that are not complete here have more in them.
		if (part !== null && !starts.includes(element) && !ends.includes(element)) cleaned.asked.push({ span: element, value: part, depth });
		const mark = take(element, MARK);
		if (mark !== null) cleaned.marked.push([element, mark]);
		const place = take(element, AT);
		// One that goes on from the piece before is there already.
		if (place !== null && !starts.includes(element)) cleaned.placed.push([element, place]);
		const heading = take(element, HEADING);
		if (heading !== null && !starts.includes(element)) cleaned.headings.push([element, heading]);
		prepare(element, address, prefix);
	}
	return cleaned;
}

/** Takes out the comments of `pieceHtml`, and says which elements each of them was in. */
function takeBorders(body: Element): { starts: Element[]; ends: Element[] } {
	const comments: Comment[] = [];
	const walker = body.ownerDocument.createTreeWalker(body, NodeFilter.SHOW_COMMENT);
	while (walker.nextNode()) comments.push(walker.currentNode as Comment);
	const around = (name: string) => {
		const elements: Element[] = [];
		let element = comments.find(({ data }) => data === name)?.parentElement;
		for (; element && element !== body; element = element.parentElement) elements.unshift(element);
		return elements;
	};
	const borders = { starts: around(START), ends: around(END) };
	for (const comment of comments) comment.remove();
	return borders;
}

function take(element: Element, name: string): string | null {
	const value = element.getAttribute(name);
	if (value !== null) element.removeAttribute(name);
	return value;
}

/** The rules for one element that DOMPurify does not have. */
function prepare(element: Element, address: MediaAddress, prefix: string) {
	const names = element.getAttribute('class');
	if (names !== null) {
		const known = names.split(/\s+/).filter((name) => CLASSES.has(name) || CLASS.test(name));
		if (known.length > 0) element.setAttribute('class', known.join(' '));
		else element.removeAttribute('class');
	}
	if (LOOKED_FOR.test(element.id)) element.removeAttribute('id');
	// Of the radio buttons with the same name only one can be chosen, also if the others are in the settings of the app.
	const name = take(element, 'name');
	if (name && NAMED.has(element.localName)) element.setAttribute('name', prefix + name);
	// The old way to write a place that links lead to.
	else if (name && element.localName === 'a' && !LOOKED_FOR.test(name)) element.setAttribute('name', name);
	// Any other number would come before all of the app.
	if (!/^(?:0|-1)$/.test(element.getAttribute('tabindex') ?? '')) element.removeAttribute('tabindex');
	const style = take(element, 'style');
	const { localName } = element;
	const allowed = style && allowedStyle(style, HIGH.has(localName));
	if (allowed) element.setAttribute('style', allowed);

	if (localName === 'a') prepareLink(element);
	else {
		element.removeAttribute('href');
		element.removeAttribute('data-href');
	}
	if (localName === 'svg') {
		// All of them are icons, and this is how large those are.
		element.setAttribute('width', '24');
		element.setAttribute('height', '24');
	}
	for (const name of ['fill', 'stroke']) {
		// Such as `url(…)`.
		const paint = element.getAttribute(name) ?? 'none';
		if (!/^(?:none|currentColor)$/.test(paint)) element.removeAttribute(name);
	}
	if (['img', 'audio', 'video', 'source'].includes(localName)) {
		prepareMedia(element, address);
	} else {
		element.removeAttribute('srcset');
		// On an embed it is the text of the link.
		if (!element.classList.contains('internal-embed')) element.removeAttribute('src');
	}
	if (localName === 'input') {
		const type = element.getAttribute('type')?.toLowerCase() ?? 'text';
		element.setAttribute('type', INPUTS.has(type) ? type : 'text');
		// `findTasks` enables those that belong to a task.
		if (type === 'checkbox') element.setAttribute('disabled', '');
	}
	if (localName === 'button') element.setAttribute('type', 'button');
}

/** Either it leads to a note, and has the name in `data-href`, or out of the app, and has an address. */
function prepareLink(link: Element) {
	const href = take(link, 'href');
	const target = take(link, 'data-href');
	if (target !== null && link.classList.contains('internal-link')) {
		link.setAttribute('data-href', target);
		return;
	}
	link.classList.remove('internal-link');
	const path = localLink(href ?? '');
	if (path !== null) {
		// As an address it would be a page of the app, which menus of the browser would load.
		if (path.startsWith('#')) link.setAttribute('href', path);
		else if (path) link.setAttribute('data-href', path);
		return;
	}
	// `//host` means the scheme of the page, which in the desktop app is its own.
	const address = href ?? '';
	const here = 'https://note.invalid/';
	// Such as `https://[`.
	if (!URL.canParse(address, here)) return;
	const url = new URL(address, URL.canParse(address) ? undefined : here);
	const scheme = url.protocol.slice(0, -1);
	if (!OUTSIDE.includes(scheme)) return;
	link.setAttribute('href', url.href);
	link.setAttribute('rel', 'noopener noreferrer');
	// The window of the app stays where it is, also if nothing takes the click.
	if (/^https?$/.test(scheme)) link.setAttribute('target', '_blank');
}

function prepareMedia(element: Element, address: MediaAddress) {
	// Of a `source` that is in one of the two. In a `picture` it has none.
	const player = element.closest('audio, video');
	const kind = element.localName === 'img' ? 'image' : player?.localName === 'audio' ? 'audio' : 'video';
	const found = address(take(element, 'src') ?? '', kind);
	if (found) {
		element.setAttribute('src', found.url);
		// The daemon refuses what does not say which page asks. Most sites do not answer that question.
		if (found.isOwn) (player ?? element).setAttribute('crossorigin', 'anonymous');
	}
	const set = take(element, 'srcset');
	if (set !== null && element.localName === 'img') {
		const isOutside = (part: string) => {
			const match = /^(\S+)(?:\s+[\d.]+[wx])?$/.exec(part.trim());
			// Not by the scheme of the page, and no `data:`, which has commas.
			const url = match && /^https?:/i.test(match[1]) ? address(match[1], 'image') : null;
			return url?.isOwn === false;
		};
		if (set.split(',').every(isOutside)) element.setAttribute('srcset', set);
	}
	// Sites are not to know where the reader is. Links have this in their `rel`.
	if (kind === 'image' && (element.hasAttribute('src') || element.hasAttribute('srcset'))) {
		element.setAttribute('referrerpolicy', 'no-referrer');
	}
}

/**
 * Text, colour, size and space, as in `style.rs`. Nothing that lays an element over others or loads something. The library writes
 * styles without `\` and comments, so what has one here goes.
 */
const STYLES = new RegExp(
	`^(?:${[
		'background(?:-color|-image)?|box-sizing|tab-size|(?:accent-)?color|direction|unicode-bidi|hyphens|opacity|(?:row-|column-)?gap|column(?:s|-count)|object-fit',
		'font(?:-(?:family|kerning|size|stretch|style|weight|variant(?:-(?:alternates|caps|east-asian|ligatures|numeric|position))?))?',
		'(?:min-|max-)?(?:width|inline-size)|min-(?:height|block-size)',
		'(?:margin|padding)(?:-(?:top|right|bottom|left|(?:block|inline)(?:-start|-end)?))?',
		'border(?:-(?:top|right|bottom|left|(?:block|inline)(?:-start|-end)?))?(?:-(?:color|style|width))?',
		'border-(?:collapse|spacing|(?:(?:top|bottom)-(?:left|right)-|(?:start|end)-(?:start|end)-)?radius)',
		'text-(?:align(?:-last)?|indent|justify|shadow|transform|wrap(?:-mode|-style)?|underline-(?:offset|position))',
		'text-decoration(?:-(?:color|line|skip-ink|style|thickness))?|vertical-align|line-(?:break|height)',
		'list-style(?:-(?:image|position|type))?|white-space(?:-collapse)?|word-(?:break|spacing|wrap)|overflow-wrap|letter-spacing'
	].join('|')})$`
);
/** The five of `object-fit`. */
const FIT = /^(?:fill|contain|cover|none|scale-down)$/i;
const COUNT = /^\+?0*[1-4]$/;
/** One number with a unit. */
const WIDTH = /^[+.\d][A-Za-z\d+.-]*[A-Za-z]$/;
/** What says how high it is, as in `clean.rs`. */
const HIGH = new Set(['img', 'video', 'audio', 'hr', 'input', 'progress', 'meter']);
/** Only for what no content can run out of: elsewhere that would be over an embedded note and its title. */
const HEIGHT = /^(?:max-)?(?:height|block-size)$/;
/** Whose numbers would lay a line or text over what is around it. */
const MOVED = /^(?:vertical-align|text-decoration(?:-thickness)?|text-underline-offset)$/;
/** Of these a `%` is no size. */
const NO_SIZE = /^(?:opacity|font-stretch|background(?:-image)?|border-.*radius)$/;
const LONGEST_STYLE = 2000;
/** About a thousand pixels, or as much as 60 `em`, for which a line can be 10 `em` high. */
const MOST = new Map(
	Object.entries({
		...{ '': 1000, '%': 100, px: 1000, pt: 750, pc: 62, em: 60, rem: 60, ex: 120, ch: 120 },
		...{ lh: 6, cm: 26, mm: 260, q: 1040, in: 10, deg: 360 }
	})
);

const FUNCTION =
	/^(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color|color-mix|contrast-color|device-cmyk|light-dark)$/i;
/** Only for a background. These have lengths too. */
const GRADIENT = /^(?:repeating-)?(?:linear|radial|conic)-gradient$/i;
/** In one declaration. They lie over one another, and each is painted: with forty, WebKit takes half a minute. */
const MOST_GRADIENTS = 4;
/** Of a text. All of its letters are painted once more for each: with a hundred, WebKit takes half a minute. */
const MOST_SHADOWS = 4;
/** Of a text in place of the bullets of a list. Each item has it again: with 1,500 letters, WebKit takes half a minute for 10,000 items. */
const LONGEST_MARKER = 20;
/** Of an angle in a colour or a gradient. It goes round, so it has no limit. */
const ANGLE = /^(?:deg|grad|rad|turn)$/i;
/** The parts of a value, each read where the last one ends. So there is one way to read it, and it takes no longer than it is long. */
const SPACE = /[ \t\n\r\f]*/y;
const SIGN = /[,!]/y;
const HEX = /#[0-9A-Fa-f]*(?![A-Za-z0-9-])/y;
/** In quotes is all but what could end them, for which `\` and a line ending count. */
const QUOTED = /"[^"\\\p{Cc}]*"|'[^'\\\p{Cc}]*'/uy;
const WORD = /[A-Za-z][A-Za-z0-9-]*/y;
const FONT_WORD = /[\p{Alphabetic}_][\p{Alphabetic}\w-]*/uy;
/** Such as `-apple-system`. */
const OWN_FONT = /-+[\p{Alphabetic}_][\p{Alphabetic}\w-]*(?!\()/uy;
/** None has a `-`, but the power can. */
const NUMBER = /\+?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?/y;
/** Nothing if it goes on with what no unit has. */
const UNIT = /[A-Za-z%]*(?![\p{Alphabetic}\w%-])/uy;
/** What a browser trims, and no other spaces. */
const trimmed = (text: string) => text.replace(/^[ \t\n\r\f]+/, '').replace(/[ \t\n\r\f]+$/, '');

function allowedStyle(style: string, hasHeight: boolean): string {
	if (style.length > LONGEST_STYLE) return '';
	const isAllowed = (declaration: string) => {
		// The library itself writes these two, for a callout that is closed and for wide tables.
		if (/^\s*(?:display:\s*none|overflow-x:\s*auto)\s*$/.test(declaration)) return true;
		const [name, ...rest] = declaration.split(':');
		const property = trimmed(name);
		// Some other letters are ASCII in small letters.
		if (!/^[A-Za-z-]+$/.test(property)) return false;
		return isStyle(property.toLowerCase(), rest.join(':'), hasHeight);
	};
	return style.split(';').filter(isAllowed).map(trimmed).join('; ');
}

/** A value without the `!important` behind it, if there is no other `!`. */
function withoutImportant(value: string): string | null {
	const at = value.indexOf('!');
	if (at < 0) return trimmed(value);
	return /^important$/i.test(trimmed(value.slice(at + 1))) ? trimmed(value.slice(0, at)) : null;
}

/** How many columns, as a plain number, and for `columns` also how wide they are at least. */
function isColumns(property: string, value: string): boolean {
	const parts = withoutImportant(value)?.split(/[ \t\n\r\f]+/) ?? [];
	const others = parts.filter((it) => !COUNT.test(it));
	if (parts.length - others.length !== 1 || others.length > 1) return false;
	return others.every((it) => property === 'columns' && WIDTH.test(it) && isStyle('width', it, false));
}

/** Words, numbers, colours, and texts in quotes for a font or a list. No bracket or quote stays open. As `is_value` in `style.rs`. */
function isStyle(property: string, value: string, hasHeight: boolean): boolean {
	if (!STYLES.test(property) && !(hasHeight && HEIGHT.test(property))) return false;
	if (/^column(?:s|-count)$/.test(property)) return isColumns(property, value);
	if (property === 'object-fit') return FIT.test(withoutImportant(value) ?? '');
	const isFont = /^font(?:-family)?$/.test(property);
	const hasText = isFont || /^list-style(?:-type)?$/.test(property);
	let isLine = property === 'line-height';
	const isBackground = /^background(?:-image)?$/.test(property);
	// Directly in one, and not in a colour there.
	let isInGradient = false;
	let gradients = 0;
	let shadows = 1;
	let [at, depth, hasAny] = [0, 0, false];
	const read = (part: RegExp) => {
		part.lastIndex = at;
		const found = part.exec(value)?.[0];
		at += found?.length ?? 0;
		return found;
	};
	for (;;) {
		read(SPACE);
		if (at >= value.length) return hasAny && depth === 0;
		hasAny = true;
		if (value[at] === ',' && property === 'text-shadow' && depth === 0 && ++shadows > MOST_SHADOWS) return false;
		if (read(SIGN) || read(HEX)) continue;
		const text = hasText && read(QUOTED);
		if (text) {
			// Not by its `length`, which counts an emoji twice.
			if (!isFont && [...text].length > LONGEST_MARKER + 2) return false;
			continue;
		}
		if (value[at] === '/') {
			// In `font`, what is behind it is the height of a line.
			isLine ||= depth === 0 && property === 'font';
			at++;
			continue;
		}
		if (value[at] === ')' && depth > 0) {
			depth--;
			isInGradient &&= depth > 0;
			at++;
			continue;
		}
		if (isFont && depth === 0 && read(OWN_FONT)) continue;
		const isName = isFont && (depth === 0 || /[A-Za-z]/.test(value[at]));
		const word = read(isName ? FONT_WORD : WORD);
		if (word) {
			if (value[at] !== '(') {
				// WebKit then takes up to seventy times as long to break a paragraph into lines.
				if (/^text-wrap(?:-style)?$/.test(property) && /^(?:balance|pretty)$/i.test(word)) return false;
				continue;
			}
			const isGradient = isBackground && depth === 0 && GRADIENT.test(word);
			if (!isGradient && !FUNCTION.test(word)) return false;
			isInGradient ||= isGradient;
			if (isGradient && ++gradients > MOST_GRADIENTS) return false;
			depth++;
			at++;
			continue;
		}
		const number = read(NUMBER);
		if (!number) return false;
		const unit = read(UNIT);
		if (unit === undefined) return false;
		if (depth > 0 && ANGLE.test(unit)) continue;
		const isLength = depth === 0 || (depth === 1 && isInGradient);
		// Of a colour. A browser takes the most that there is for more.
		if (!isLength && /^%?$/.test(unit)) continue;
		if (!isLength || !isSize(property, Number(number), unit, isLine)) return false;
	}
}

/** Larger ones would move the rest of the page out of sight, and lower lines be over others. */
function isSize(property: string, size: number, unit: string, isLine: boolean): boolean {
	const most = MOST.get(unit.toLowerCase()) ?? -1;
	// With a unit or a `%`, what is inside has the same height, however large its text is.
	if (isLine) return !unit && size >= 1 && size <= 10;
	if (MOVED.test(property)) return false;
	if (unit === '%') return size <= (/^font(?:-size)?$/.test(property) ? 6000 : NO_SIZE.test(property) ? 1000 : most);
	// It is beside its text, and over other text there. In a unit of large text it would be far away, also from small text inside.
	if (property === 'text-shadow' && /^(?:em|ex|ch|lh)$/i.test(unit)) return false;
	return size <= (property === 'text-shadow' ? most / 50 : most);
}

