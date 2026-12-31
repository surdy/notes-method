/**
 * A paragraph that is so long that a browser would stop for seconds, or for minutes: see `LineCost`. It is parted into
 * blocks, each of which is laid out for itself. All of the text stays, and only its lines end at other places. The same for
 * `details` with very much in it.
 */
import { BLOCKS, hasColumns, IN_COLUMNS, LayoutCost, LETTERS, LineCost, LINES, lookOf, NARROW, narrowness, WHOLE, type Lines, type Look } from './layout-cost';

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
	for (const parent of parents) await partLine(parent, works, pause, stretchIn(parent), parent === root ? line : { isOpen: false, last: null });
	if (parents.has(root)) return;
	const last = [...root.childNodes].findLast((node) => !isSpace(node));
	if (last) line.isOpen = !endsLine(last) && !endsWithBreak(last);
}

function stretchIn(parent: Node): number {
	let levels = 0;
	for (let node: Node | null = parent; node; node = node.parentNode) if (node instanceof Element && hasColumns(node)) levels += 1;
	return STRETCH / IN_COLUMNS.line[Math.min(levels, 2)];
}

/** Each stretch of what is in `parent` and does not end a line comes into a block. */
async function partLine(parent: Node, works: Map<Node, number>, pause: () => Promise<void>, most: number, line: Line) {
	let group: Node[] = [];
	let sum = 0;
	const flush = () => {
		if (group.every(isSpace)) {
			// Such as between two paragraphs. If the line goes on, it is part of it.
			if (line.isOpen) line.last?.append(...group);
		} else {
			const isEnd = endsWithBreak(group.at(-1)!);
			const block = wrap(group);
			if (line.isOpen) goesOn.add(block);
			[line.isOpen, line.last] = [!isEnd, isEnd ? null : block];
		}
		[group, sum] = [[], 0];
	};
	for (const node of [...parent.childNodes]) {
		await pause();
		if (endsLine(node)) {
			flush();
			[line.isOpen, line.last] = [false, null];
			continue;
		}
		if (nameOf(node) === 'br') {
			// It ends the line that it is in. In the next block it would be an empty one, also after a space.
			if (line.isOpen && group.every(isSpace)) {
				line.last?.append(...group, node);
				[line.isOpen, line.last, group, sum] = [false, null, [], 0];
				continue;
			}
			group.push(node);
			sum += 1;
			if (sum > most / 2 || group.length > MOST_NODES / 2) flush();
			continue;
		}
		const work = workOf(node, works);
		if (work > most && !WHOLE.has(nameOf(node))) {
			flush();
			if (node instanceof Text) await partText(node, pause, most, line);
			else await partLine(node, works, pause, most, line);
			continue;
		}
		if (sum + work > most || group.length === MOST_NODES) flush();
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
	for (const part of [nodes.slice(0, Math.max(title, 0)), nodes.slice(title + 1)]) {
		for (let at = 0; at < part.length; at += MOST_NODES) {
			const isLine = at > 0 && !endsLine(part[at - 1]) && !endsLine(part[at]) && !endsWithBreak(part[at - 1]);
			const block = wrap(part.slice(at, at + MOST_NODES));
			if (isLine) goesOn.add(block);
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

/** What the styles around a text do to its letters, and whether there is little room for them. */
function around(text: Node): { look: Look; isNarrow: boolean } {
	let look: Look = 'usual';
	let narrow = 0;
	for (let node = text.parentNode; node instanceof Element; node = node.parentNode) {
		const own = lookOf(node);
		if (own === 'slow' || look === 'usual') look = own;
		narrow += narrowness(node);
	}
	return { look, isNarrow: narrow >= NARROW };
}

async function partText(text: Text, pause: () => Promise<void>, most: number, line: Line) {
	const parts: Element[] = [];
	const { look, isNarrow } = around(text);
	// The work of these goes up by the third power of the length, so with half of it only a quarter is left for the whole text.
	if (look === 'slow') most /= 8;
	for (const [from, to] of stretches(text.data, 0, text.data.length, most, isNarrow ? 'narrow' : 'wide', look)) {
		await pause();
		const block = document.createElement('div');
		block.textContent = text.data.slice(from, to);
		blocks.add(block);
		parts.push(block);
		if (line.isOpen) goesOn.add(block);
		[line.isOpen, line.last] = [true, block];
	}
	text.replaceWith(...parts);
}

function workOf(node: Node, works: Map<Node, number>): number {
	const own = (it: Node) => works.get(it) ?? 1 + (it instanceof Text ? it.length / LETTERS : 0);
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
			text += (isAsWritten(before.border) ? spaces : spaces && !breaks ? ' ' : '') + breaks;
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

const isAsWritten = (element: Element) => /pre|break-spaces/.test(getComputedStyle(element).whiteSpace);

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
