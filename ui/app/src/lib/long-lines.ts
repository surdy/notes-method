/**
 * A paragraph that is so long that a browser would stop for seconds, or for minutes: see `LineCost`. It is parted into
 * blocks, each of which is laid out for itself. All of the text stays, and only its lines end at other places. The same for
 * `details` with very much in it.
 */
import { BLOCKS, LayoutCost, LETTERS, LineCost, LINES, WHOLE } from './layout-cost';

/** The work of each block. */
const STRETCH = 20_000;
/** And the most nodes that are in it. */
const MOST_NODES = 2000;
/** A block ends at a space if there is one among so many letters before. */
const NEAR = 500;

const nameOf = (node: Node) => node.nodeName.toLowerCase();
const endsLine = (node: Node) => BLOCKS.has(nameOf(node)) || (LINES.has(nameOf(node)) && nameOf(node) !== 'br');
const endsWithBreak = (node: Node): boolean => nameOf(node) === 'br' || (!!node.lastChild && endsWithBreak(node.lastChild));
/** Those of the blocks that go on with the line of the one before. */
const goesOn = new WeakSet<Element>();

/** Parts all long lines in `root`. */
export async function partLongLines(root: ParentNode & Node, pause: () => Promise<void>) {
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
		parents.add(parent);
	}
	for (const parent of parents) await partLine(parent, works, pause, { last: null });
}

/** `last` is the block before, if the line goes on after it. */
type Line = { last: Element | null };

/** Each stretch of what is in `parent` and does not end a line comes into a block. */
async function partLine(parent: Node, works: Map<Node, number>, pause: () => Promise<void>, line: Line) {
	let group: Node[] = [];
	let sum = 0;
	const flush = () => {
		if (group.some(({ nodeType }) => nodeType !== Node.COMMENT_NODE)) {
			const isEnd = endsWithBreak(group.at(-1)!);
			const block = wrap(group);
			if (line.last) goesOn.add(block);
			line.last = isEnd ? null : block;
		}
		[group, sum] = [[], 0];
	};
	for (const node of [...parent.childNodes]) {
		await pause();
		if (endsLine(node)) {
			flush();
			line.last = null;
			continue;
		}
		if (nameOf(node) === 'br') {
			// It ends the line of the block that it is in. In the next one it would be an empty line.
			if (group.length === 0 && line.last) {
				line.last.append(node);
				line.last = null;
				continue;
			}
			group.push(node);
			sum += 1;
			if (sum > STRETCH / 2 || group.length > MOST_NODES / 2) flush();
			continue;
		}
		const work = workOf(node, works);
		if (work > STRETCH && !WHOLE.has(nameOf(node))) {
			flush();
			if (node instanceof Text) await partText(node, pause, line);
			else await partLine(node, works, pause, line);
			continue;
		}
		if (sum + work > STRETCH || group.length === MOST_NODES) flush();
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
	nodes[0].parentNode!.insertBefore(block, nodes[0]);
	block.append(...nodes);
	return block;
}

async function partText(text: Text, pause: () => Promise<void>, line: Line) {
	const blocks: Element[] = [];
	for (const [from, to] of stretches(text.data, 0, text.data.length, STRETCH)) {
		await pause();
		const block = document.createElement('div');
		block.textContent = text.data.slice(from, to);
		blocks.push(block);
		if (line.last) goesOn.add(block);
		line.last = block;
	}
	text.replaceWith(...blocks);
}

function workOf(node: Node, works: Map<Node, number>): number {
	const own = (it: Node) => works.get(it) ?? 1 + (it instanceof Text ? it.length / LETTERS : 0);
	let work = own(node);
	const walker = document.createTreeWalker(node, NodeFilter.SHOW_ALL);
	while (walker.nextNode()) work += own(walker.currentNode);
	return work;
}

/** Parts a text by the work that it is to lay out each stretch for itself. If it can, it does so after a line break, which nobody sees in code. */
export function* stretches(text: string, from: number, to: number, most: number): Generator<[number, number, number]> {
	while (from < to) {
		const { work, end } = new LineCost().add(text, from, to, most, 'wide');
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
	const borders = [...note.querySelectorAll('div')].filter((block) => goesOn.has(block) && range.comparePoint(block, 0) === 0);
	if (borders.length === 0) return;
	const { anchorNode, anchorOffset, focusNode, focusOffset } = selection!;
	const part = range.cloneRange();
	let text = '';
	/** The spaces at the last border. */
	let spaces: string | null = null;
	for (const border of [...borders, null]) {
		if (border) part.setEndBefore(border);
		else part.setEnd(range.endContainer, range.endOffset);
		const written = part.toString();
		selection!.removeAllRanges();
		selection!.addRange(part);
		let shown = selection!.toString();
		if (spaces !== null) {
			spaces += /^[ \t\n\r\f]*/.exec(written)![0];
			text += part.startContainer instanceof Element && isAsWritten(part.startContainer) ? spaces : spaces && ' ';
			shown = shown.replace(/^[ \t\n\r\f]+/, '');
		}
		if (border) {
			shown = shown.replace(/[ \t\n\r\f]+$/, '');
			spaces = /[ \t\n\r\f]*$/.exec(written)![0];
			part.setStart(border, 0);
		}
		text += shown;
	}
	selection!.setBaseAndExtent(anchorNode!, anchorOffset, focusNode!, focusOffset);
	clipboardData.setData('text/plain', text);
	event.preventDefault();
}

const isAsWritten = (element: Element) => /pre|break-spaces/.test(getComputedStyle(element).whiteSpace);
