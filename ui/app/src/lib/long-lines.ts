/**
 * A paragraph that is so long that a browser would stop for seconds, or for minutes: see `LineCost`. Its start stays as it
 * is, and the rest is parted into blocks, each of which is laid out for itself. All of the text stays, and only the last line
 * of each part can end earlier. The same for `details` with very much in it.
 */
import { BLOCKS, directionOfText, hasColumns, IN_COLUMNS, LayoutCost, LETTERS, LineCost, LINES, lookOf, NARROW, narrowness, WHOLE, type Lines, type Look } from './layout-cost';

/** The work of each block. In columns it is less, as the browser lays them out again and again. */
const STRETCH = 20_000;
/** And the most nodes that are in it. */
const MOST_NODES = 2000;
/** A block ends at a space if there is one among so many letters before. */
const NEAR = 500;

const nameOf = (node: Node) => node.nodeName.toLowerCase();
const endsLine = (node: Node) => BLOCKS.has(nameOf(node)) || (LINES.has(nameOf(node)) && nameOf(node) !== 'br');
const endsWithBreak = (node: Node): boolean => nameOf(node) === 'br' || (!!node.lastChild && endsWithBreak(node.lastChild));
const isSpace = (node: Node) => node instanceof Comment || (node instanceof Text && !/[^ \t\n\r\f]/.test(node.data));
/** All of the blocks, and those that go on with the line before them. */
const blocks = new WeakSet<Element>();
const goesOn = new WeakSet<Element>();

/** Where a line is while it is parted: whether it goes on, and the block that is its last one, if there is one. */
export type Line = { isOpen: boolean; last: Element | null };

/** What is the same for all blocks that a paragraph is parted into. */
type Parting = {
	works: Map<Node, number>;
	pause: () => Promise<void>;
	/** The work of each block. */
	most: number;
	line: Line;
	/** Whether the start of a line stays as it is: with its indentation, and next to its bullet. */
	keeps: boolean;
	/** How much work and how many nodes still can stay there. */
	left: number;
	room: number;
	/** What comes is the first line of the element. */
	isFirst: boolean;
	indent: Indent;
	/** Whether its style says something about the last line. */
	hasLastLine: boolean;
	/** Each of its lines has the direction of its first letter, up to a break. */
	hasOwnDirections: boolean;
	/** Of the letters in the block that is open. */
	cost: LineCost;
	/** What is around the texts in an element. */
	rooms: Map<Node, Around>;
};

/**
 * Parts all long lines in `root`. A page comes in several calls, and a line that is in no element can go on in the next one:
 * then all of them get the same `line`.
 */
export async function partLongLines(root: ParentNode & Node, pause: () => Promise<void>, line: Line = { isOpen: false, last: null }) {
	for (const details of root.querySelectorAll('details')) {
		await pause();
		partDetails(details);
	}
	const count = new LayoutCost(Infinity, Infinity, () => {
		throw new Error('There is no limit.');
	});
	const works = await count.count(root, pause);
	count.endLine();
	// More than one line can be in the same element, between its blocks. The texts are not there any more once it is parted.
	const parents = new Set<Node>();
	for (const start of count.long) {
		let parent = start.parentNode!;
		while (parent !== root && !endsLine(parent)) parent = parent.parentNode!;
		// Such as a field, whose text is no text in blocks.
		if (!WHOLE.has(nameOf(parent))) parents.add(parent);
	}
	// After a block, the rest of the line would be a new one.
	const first = [...root.childNodes].find((node) => !isSpace(node));
	if (first && endsLine(first)) [line.isOpen, line.last] = [false, null];
	else if (first && line.last) parents.add(root);
	for (const parent of parents) {
		const parting = partingOf(parent, parent === root ? line : null, works, pause);
		await partLine(parent, parting);
		if (parting.hasOwnDirections) tellDirections(parent);
	}
	if (parents.has(root)) return;
	const last = [...root.childNodes].findLast((node) => !isSpace(node));
	if (last) line.isOpen = !endsLine(last) && !endsWithBreak(last);
}

function stretchIn(parent: Node): number {
	let levels = 0;
	for (let node: Node | null = parent; node; node = node.parentNode) if (node instanceof Element && hasColumns(node)) levels += 1;
	return STRETCH / IN_COLUMNS.line[Math.min(levels, 2)];
}

type Indent = { isHanging: boolean; isEachLine: boolean; size: string };

/** What the style of an element, or of one around it, says. Nothing if the browser does not know the value. */
function styleAt(parent: Node, name: string): string {
	for (let node: Node | null = parent; node; node = node.parentNode) {
		const value = node instanceof HTMLElement ? node.style.getPropertyValue(name) : '';
		if (value && !/^(?:inherit|unset)$/.test(value)) return value;
	}
	return '';
}

function indentOf(parent: Node): Indent {
	const words = styleAt(parent, 'text-indent').split(/\s+/);
	const size = words.find((it) => /^[\d.]/.test(it)) ?? '0';
	return { isHanging: words.includes('hanging'), isEachLine: words.includes('each-line'), size };
}

/** `line` is that of a page which comes in several calls. */
function partingOf(parent: Node, line: Line | null, works: Map<Node, number>, pause: () => Promise<void>): Parting {
	const most = stretchIn(parent);
	const hasLastLine = !/^(?:|auto|initial|revert|revert-layer)$/.test(styleAt(parent, 'text-align-last'));
	const indent = indentOf(parent);
	// In an item with blocks, Chromium leaves out the indentation of a text that is in none.
	const isInside = /inside/.test(styleAt(parent, 'list-style-position') || styleAt(parent, 'list-style'));
	const needsBlock = nameOf(parent) === 'li' && parseFloat(indent.size) > 0 && !isInside && ![...parent.childNodes].some(endsLine);
	// What is in no block cannot have a last line that is unlike that of the paragraph.
	const hasOwnDirections = bidiOf(parent) === 'plaintext';
	const keeps = !line && !hasLastLine && !needsBlock && !hasOwnDirections;
	const state = { left: keeps ? most : 0, room: MOST_NODES, isFirst: !line };
	return { works, pause, most, line: line ?? { isOpen: false, last: null }, keeps, ...state, indent, hasLastLine, hasOwnDirections, cost: new LineCost(), rooms: new Map() };
}

/** The line ends with an element that is a block itself. */
function endLine(it: Parting) {
	[it.line.isOpen, it.line.last, it.isFirst] = [false, null, false];
	[it.left, it.room, it.cost] = [it.keeps ? it.most : 0, MOST_NODES, new LineCost()];
}

/** A block goes on with the line before it, unless that ends with a break. */
function goOn(it: Parting, block: Element, parent: Node) {
	const { line, indent } = it;
	if (isTurned(parent)) block.classList.add('line-turned');
	if (!it.isFirst) asRest(block, indent, line.isOpen);
	it.isFirst = false;
	if (!line.isOpen) return;
	goesOn.add(block);
	// The last line of a block is not the last one of the paragraph. Lines that end with a break are like that one.
	if (it.hasLastLine && !line.last?.querySelector('br')) line.last?.classList.add('line-open');
}

/** Its first line is not the first one of the paragraph. */
function asRest(block: HTMLElement | Element, { isHanging, isEachLine, size }: Indent, isOpen: boolean) {
	block.classList.add('line-rest');
	if (isEachLine && !isOpen) block.classList.add('line-indented');
	else if (isHanging) (block as HTMLElement).style.cssText = `text-indent: 0px; margin-inline-start: ${size}`;
}

/** Elements that get `dir="auto"` when they are complete. */
export const autos = new WeakSet<Element>();

/** What the element itself says about the order of its letters. */
function bidiOf(node: Node): string {
	const own = node instanceof HTMLElement ? node.style.getPropertyValue('unicode-bidi') : '';
	if (own || !(node instanceof HTMLElement)) return own;
	// So it is in browsers.
	if (node.localName === 'pre' && (node.dir === 'auto' || autos.has(node))) return 'plaintext';
	if (node.localName === 'bdo') return 'isolate-override';
	return node.localName === 'bdi' || node.hasAttribute('dir') ? 'isolate' : '';
}

/** Whether each line break in the text ends a line. */
function isAsWritten(text: Node): boolean {
	for (let node = text.parentNode; node instanceof HTMLElement; node = node.parentNode) {
		const own = node.style.getPropertyValue('white-space');
		if (own && !/^(?:inherit|unset)$/.test(own)) return /pre|break-spaces/.test(own);
		if (node.localName === 'pre') return true;
	}
	return false;
}

/** Whether all letters there have the direction of the element. A block in it would not go by that. */
function isTurned(parent: Node): boolean {
	for (let node: Node | null = parent; node; node = node.parentNode) {
		const own = bidiOf(node);
		if (own && !/^(?:normal|embed)$/.test(own)) return own.includes('override');
		if (endsLine(node)) return false;
	}
	return false;
}

/** What gives a line its direction, or ends it. Browsers look into `<bdi>` for that, too. */
const STRONG = /[\p{L}\p{Nl}\p{Mc}\u061c\u200e\u200f\n]/gu;
const directionOfLetter = (letter: string) => (/[\u061c\u200f]/.test(letter) ? 'rtl' : (directionOfText(letter) ?? 'ltr'));

type Direction = 'ltr' | 'rtl' | null;

/**
 * With `plaintext`, a line has the direction of its first letter, and so have those that go on with it. In a block of its own it
 * would go by the first letter of the block, so a sign of the direction comes before that, where it is another one.
 */
function tellDirections(parent: Node) {
	let line: Direction = null;
	/** The blocks that the line is in, each with its own first letter. */
	let parts: { block: Element; own: Direction }[] = [];
	const end = () => {
		for (const { block, own } of parts) {
			if (!line || own === line) continue;
			block.classList.add(`line-${line}`);
			// Behind the sign, a space would be shown. Between two blocks there is none.
			const first = document.createTreeWalker(block, NodeFilter.SHOW_TEXT).nextNode();
			const spaces = first instanceof Text && !isAsWritten(first) ? /^[ \t\n\r\f]+/.exec(first.data)?.[0] : null;
			if (!spaces) continue;
			(first as Text).data = (first as Text).data.slice(spaces.length);
			block.before(spaces);
		}
		[line, parts] = [null, []];
	};
	const read = (node: Node) => {
		const isOurs = node instanceof Element && blocks.has(node);
		if (node instanceof Text) {
			const keepsBreaks = isAsWritten(node);
			/** Nothing in the rest of the text can matter. */
			const isKnown = () => !keepsBreaks && line && (!parts.length || parts.at(-1)!.own);
			if (isKnown()) return;
			for (const [letter] of node.data.matchAll(STRONG)) {
				if (letter === '\n') {
					if (keepsBreaks) end();
					continue;
				}
				line ??= directionOfLetter(letter);
				if (parts.length) parts.at(-1)!.own ??= directionOfLetter(letter);
				if (isKnown()) return;
			}
			return;
		}
		if (nameOf(node) === 'br' || (!isOurs && endsLine(node))) return end();
		if (isOurs) {
			(node as Element).classList.add('line-own');
			parts.push({ block: node as Element, own: null });
		} else if (WHOLE.has(nameOf(node)) || nameOf(node) === 'button') return;
		for (const child of [...node.childNodes]) read(child);
	};
	for (const child of [...parent.childNodes]) read(child);
	end();
}

/** In an inline element, as an embedded note is. */
const hasBlocks = (node: Node) =>
	node instanceof Element && !WHOLE.has(nameOf(node)) && nameOf(node) !== 'button' && node.querySelector(ALL_BLOCKS) !== null;
const ALL_BLOCKS = [...BLOCKS].join();

/** Each stretch of what is in `parent` and does not end a line comes into a block. */
async function partLine(parent: Node, it: Parting) {
	const { pause, most, line } = it;
	let group: Node[] = [];
	let sum = 0;
	const flush = () => {
		if (group.every(isSpace)) {
			// Such as between two paragraphs. If the line goes on, it is part of it.
			if (line.isOpen) line.last?.append(...group);
		} else {
			const isEnd = endsWithBreak(group.at(-1)!);
			const block = wrap(group);
			goOn(it, block, parent);
			[line.isOpen, line.last] = [!isEnd, isEnd ? null : block];
		}
		[group, sum, it.cost] = [[], 0, new LineCost()];
	};
	for (const node of [...parent.childNodes]) {
		await pause();
		if (endsLine(node)) {
			flush();
			endLine(it);
			continue;
		}
		if (nameOf(node) === 'br') {
			if (it.left > 0) {
				[line.isOpen, it.isFirst] = [false, false];
				it.left = it.left > most / 2 && it.room > MOST_NODES / 2 ? it.left - 1 : 0;
				it.room -= 1;
				continue;
			}
			// It ends the line that it is in. In the next block it would be an empty one, also after a space.
			if (line.isOpen && group.every(isSpace)) {
				line.last?.append(...group, node);
				[line.isOpen, line.last, group, sum] = [false, null, [], 0];
				continue;
			}
			group.push(node);
			sum += 1;
			if (sum > most / 2 || group.length > MOST_NODES / 2 || it.indent.isEachLine) flush();
			continue;
		}
		const before = Object.assign(new LineCost(), it.cost);
		let work = workOf(node, it);
		const isWhole = WHOLE.has(nameOf(node));
		if ((work > most && !isWhole) || hasBlocks(node)) {
			flush();
			// What is in it is counted one by one.
			if (it.left > 0) it.cost = before;
			if (node instanceof Text) await partText(node, it);
			else await partLine(node, it);
			continue;
		}
		if (it.left > 0) {
			if ((work <= it.left && it.room > 0) || it.left === most) {
				it.left -= work;
				it.room -= 1;
				if (!isSpace(node)) [line.isOpen, it.isFirst] = [!endsWithBreak(node), false];
				continue;
			}
			// A block starts with this.
			[it.left, it.cost] = [0, new LineCost()];
			work = workOf(node, it);
		}
		if (sum + work > most || group.length === MOST_NODES) {
			flush();
			work = workOf(node, it);
		}
		group.push(node);
		sum += work;
	}
	flush();
}

/** When something is added to it, WebKit goes through all that is right in it: 7 seconds for 10,000 elements, or none in blocks. */
function partDetails(details: Element) {
	if (details.childNodes.length <= MOST_NODES) return;
	const nodes = [...details.childNodes];
	const title = nodes.findIndex((node) => nameOf(node) === 'summary');
	const indent = indentOf(details);
	for (const part of [nodes.slice(0, Math.max(title, 0)), nodes.slice(title + 1)]) {
		for (let at = 0; at < part.length; at += MOST_NODES) {
			const all = part.slice(at, at + MOST_NODES);
			const end = all.findIndex((node) => endsLine(node) || hasBlocks(node));
			const start = at > 0 ? all.splice(0, end < 0 ? all.length : end) : [];
			if (!start.every(isSpace)) {
				const isOpen = !endsLine(part[at - 1]) && !endsWithBreak(part[at - 1]);
				const block = wrap(start);
				asRest(block, indent, isOpen);
				if (isTurned(details)) block.classList.add('line-turned');
				if (isOpen) goesOn.add(block);
			}
			if (all.length > 0) wrap(all);
		}
	}
}

function wrap(nodes: Node[]): Element {
	const block = document.createElement('div');
	blocks.add(block);
	nodes[0].parentNode!.insertBefore(block, nodes[0]);
	block.append(...nodes);
	return block;
}

type Around = { look: Look; isNarrow: boolean };

/** What the styles around a text do to its letters, and whether there is little room for them. */
function around(text: Node): Around {
	let look: Look = 'usual';
	let narrow = 0;
	let isInColumns = false;
	for (let node = text.parentNode; node instanceof Element; node = node.parentNode) {
		const own = lookOf(node);
		if (own === 'slow' || look === 'usual' || (own === 'unsure' && look === 'other')) look = own;
		isInColumns ||= hasColumns(node);
		narrow += narrowness(node);
	}
	if (look === 'unsure' && isInColumns) look = 'slow';
	return { look, isNarrow: narrow >= NARROW };
}

/** Whether each line places all letters before it again. */
const isAnew = (look: Look, text: string) => look === 'slow' || (look === 'unsure' && /[^\0-\u024f]/.test(text));

async function partText(text: Text, it: Parting) {
	const { line } = it;
	const { look, isNarrow } = around(text);
	// The work of these goes up by the third power of the length, so with half of it only a quarter is left for the whole text.
	const { data } = text;
	const share = isAnew(look, data) ? 8 : 1;
	const part = (from: number, most: number) => stretches(data, from, data.length, most / share, isNarrow ? 'narrow' : 'wide', look);
	let from = 0;
	if (it.left > 0) {
		// With very little left, that would be in the middle of a word.
		from = part(0, Math.max(it.left, it.most / 2)).next().value![1];
		[it.left, it.isFirst, line.isOpen, line.last] = [0, false, true, null];
	}
	const parts: Element[] = [];
	for (const [start, end] of part(from, it.most)) {
		await it.pause();
		const block = document.createElement('div');
		block.textContent = data.slice(start, end);
		blocks.add(block);
		parts.push(block);
		goOn(it, block, text.parentNode!);
		[line.isOpen, line.last] = [true, block];
	}
	it.cost = new LineCost();
	text.after(...parts);
	if (from === 0) text.remove();
	else if (from < data.length) text.data = data.slice(0, from);
}

/** What it is in the block that is open. In the whole paragraph, letters that are placed again for each line are more work the later they come. */
function workOf(node: Node, { works, cost, rooms }: Parting): number {
	const own = (it: Node) => {
		const work = works.get(it) ?? 1 + (it instanceof Text ? it.length / LETTERS : 0);
		const parent = it.parentNode;
		if (!(it instanceof Text) || !parent) return work;
		const room = rooms.get(parent) ?? around(it);
		rooms.set(parent, room);
		if (!isAnew(room.look, it.data)) return work;
		return Math.min(work, 1 + cost.add(it.data, 0, it.length, work, room.isNarrow ? 'narrow' : 'wide', room.look).work);
	};
	let work = own(node);
	const walker = document.createTreeWalker(node, NodeFilter.SHOW_ALL);
	while (walker.nextNode()) work += own(walker.currentNode);
	return work;
}

/** Parts a text by the work that it is to lay out each stretch for itself. If it can, it does so after a line break, which nobody sees in code. */
export function* stretches(text: string, from: number, to: number, most: number, lines: Lines = 'wide', look: Look = 'usual'): Generator<[number, number, number]> {
	while (from < to) {
		const { work, end } = new LineCost().add(text, from, to, most, lines, look);
		let next = end;
		const line = text.lastIndexOf('\n', end - 1) + 1;
		if (end < to && line > from) next = line;
		else if (end < to) {
			const near = text.slice(Math.max(end - NEAR, from + 1), end);
			const space = /\s\S*$/.exec(near);
			if (space) next = end - near.length + space.index + 1;
			// Marks belong to the letter before them, unless there is no end of them.
			else next = end - (/[^\p{M}\u200d][\p{M}\u200d]*$/u.exec(near)?.[0].length ?? 0);
			if (next <= from) next = end;
		}
		yield [from, next, work];
		from = next;
	}
}

/**
 * Copies what is selected as if no line in `note` was parted. A browser would write a line break after each block, and
 * leave out the space at its end.
 */
export function copyWhole(event: ClipboardEvent, note: Element | undefined) {
	const { clipboardData } = event;
	const selection = getSelection();
	const range = selection?.rangeCount ? selection.getRangeAt(0) : null;
	if (event.defaultPrevented || !clipboardData || !note || !range?.intersectsNode(note)) return;
	// In a field, that is what is copied.
	if (/^(?:input|textarea)$/i.test(document.activeElement?.localName ?? '')) return;
	const borders = [...note.querySelectorAll('div, td, th')].filter(
		(border) => (goesOn.has(border) || isAfterParted(border)) && range.comparePoint(border, 0) === 0
	);
	if (borders.length === 0) return;
	const { anchorNode, anchorOffset, focusNode, focusOffset } = selection!;
	const part = range.cloneRange();
	let text = '';
	let before: { border: Element; spaces: string } | null = null;
	for (const border of [...borders, null]) {
		if (border) part.setEndBefore(border);
		else part.setEnd(range.endContainer, range.endOffset);
		const written = part.toString();
		selection!.removeAllRanges();
		selection!.addRange(part);
		let shown = selection!.toString();
		if (before && !goesOn.has(before.border)) {
			text += '\t';
		} else if (before) {
			const spaces = before.spaces + /^[ \t\n\r\f]*/.exec(written)![0];
			const breaks = breaksAtStart(before.border, range);
			text += (isShownAsWritten(before.border) ? spaces : spaces && !breaks ? ' ' : '') + breaks;
			shown = shown.replace(/^[ \t\n\r\f]+/, '');
		}
		if (border) {
			// Also the line break that the browser has at the end of each block. One of the note would have ended the line.
			shown = shown.replace(/[ \t\n\r\f]+$/, '');
			before = { border, spaces: /[ \t\n\r\f]*$/.exec(written)![0] };
			part.setStart(border, 0);
		}
		text += shown;
	}
	selection!.setBaseAndExtent(anchorNode!, anchorOffset, focusNode!, focusOffset);
	clipboardData.setData('text/plain', text);
	event.preventDefault();
}

const isShownAsWritten = (element: Element) => /pre|break-spaces/.test(getComputedStyle(element).whiteSpace);

/** For each `<br>` that is before any text, as in `<b> <br></b>`. */
function breaksAtStart(block: Element, range: Range): string {
	const nodes = document.createTreeWalker(block, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
	let breaks = '';
	for (let node = nodes.nextNode(); node && range.intersectsNode(node); node = nodes.nextNode()) {
		if (nameOf(node) === 'br') breaks += '\n';
		else if (WHOLE.has(nameOf(node)) || (node instanceof Text && !isSpace(node))) break;
	}
	return breaks;
}

/** A cell that follows one whose text ends with a block: the browser would write a line break between them, and no tab. */
function isAfterParted(cell: Element): boolean {
	let last: Element | null = /^t[dh]$/.test(cell.localName) ? cell.previousElementSibling : null;
	while (last && !blocks.has(last)) {
		last = last.lastElementChild;
		if (last && !blocks.has(last) && endsLine(last)) return false;
	}
	return !!last;
}
