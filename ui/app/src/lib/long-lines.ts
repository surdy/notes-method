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
const endsLine = (node: Node) => BLOCKS.has(nameOf(node)) || LINES.has(nameOf(node));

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
	const parted = new Set<Node>();
	for (const start of count.long) {
		let parent = start.parentNode!;
		while (parent !== root && !endsLine(parent)) parent = parent.parentNode!;
		// More than one can be in the same element, between its blocks.
		if (parted.has(parent)) continue;
		parted.add(parent);
		await partLine(parent, works, pause);
	}
}

/** Each stretch of what is in `parent` and does not end a line comes into a block. */
async function partLine(parent: Node, works: Map<Node, number>, pause: () => Promise<void>) {
	let group: Node[] = [];
	let sum = 0;
	const flush = () => {
		if (group.some(({ nodeType }) => nodeType !== Node.COMMENT_NODE)) wrap(group);
		[group, sum] = [[], 0];
	};
	for (const node of [...parent.childNodes]) {
		await pause();
		if (endsLine(node)) {
			flush();
			continue;
		}
		const work = workOf(node, works);
		if (work > STRETCH && !WHOLE.has(nameOf(node))) {
			flush();
			if (node instanceof Text) await partText(node, pause);
			else await partLine(node, works, pause);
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
		for (let at = 0; at < part.length; at += MOST_NODES) wrap(part.slice(at, at + MOST_NODES));
	}
}

function wrap(nodes: Node[]) {
	const block = document.createElement('div');
	nodes[0].parentNode!.insertBefore(block, nodes[0]);
	block.append(...nodes);
}

async function partText(text: Text, pause: () => Promise<void>) {
	const blocks: Node[] = [];
	for (const [from, to] of stretches(text.data, 0, text.data.length, STRETCH)) {
		await pause();
		const block = document.createElement('div');
		block.textContent = text.data.slice(from, to);
		blocks.push(block);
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
