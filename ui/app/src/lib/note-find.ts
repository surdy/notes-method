/** Finds, shows and marks a text on the page of a note, such as what was searched for. */

/** How far from its place the text may be, as HTML of a note is cleaned after its text was counted. In letters. */
const SLACK = 200;
/** The name of the mark for `::highlight()`. */
const NAME = 'note-hit';

/**
 * The `text` that has about `before` letters between it and the start of `place`. If there are several, it is the nearest. What is in
 * elements that are `other` does not count: those are of other notes.
 */
export function findText(page: Element, place: Element, text: string, before: number, isOther: (element: Element) => boolean, slack = SLACK): Range | null {
	const walker = page.ownerDocument.createTreeWalker(page, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, (node) =>
		node instanceof Element && isOther(node) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT
	);
	walker.currentNode = place;
	const most = before + text.length + slack;
	const nodes: { node: Text; start: number }[] = [];
	const pieces: string[] = [];
	let length = 0;
	while (length < most && walker.nextNode()) {
		const node = walker.currentNode;
		if (!(node instanceof Text)) continue;
		nodes.push({ node, start: length });
		pieces.push(node.data);
		length += node.length;
	}
	const all = pieces.join('');
	const distance = (at: number) => Math.abs(at - before);
	let found = -1;
	for (let at = all.indexOf(text, Math.max(0, before - slack)); text && at >= 0 && at <= before + slack; at = all.indexOf(text, at + 1)) {
		if (found < 0 || distance(at) < distance(found)) found = at;
	}
	if (found < 0) return null;
	const end = found + text.length;
	const first = nodes.findLast(({ start }) => start <= found)!;
	const last = nodes.findLast(({ start }) => start < end)!;
	const range = page.ownerDocument.createRange();
	range.setStart(first.node, found - first.start);
	range.setEnd(last.node, end - last.start);
	return range;
}

/** Marks this text and no other one, without a change to the page. An older browser only selects it. */
export function markText(range: Range | null) {
	if (typeof CSS !== 'undefined' && CSS.highlights) {
		if (range) CSS.highlights.set(NAME, new Highlight(range));
		else CSS.highlights.delete(NAME);
	} else if (range) {
		getSelection()?.removeAllRanges();
		getSelection()?.addRange(range);
	}
}

/** Scrolls the note, and also a table or code that the text is in. */
export function scrollToText(scroller: Element, range: Range) {
	for (let box = range.startContainer.parentElement; box; box = box.parentElement) {
		const { overflowX, overflowY } = getComputedStyle(box);
		const scrolls = (overflow: string) => /auto|scroll/.test(overflow);
		const [inner, outer] = [range.getBoundingClientRect(), box.getBoundingClientRect()];
		if (scrolls(overflowX) && (inner.left < outer.left || inner.right > outer.right)) {
			box.scrollLeft += inner.left - outer.left - box.clientWidth / 3;
		}
		if (scrolls(overflowY)) box.scrollTop += inner.top - outer.top - box.clientHeight / 3;
		if (box === scroller) return;
	}
}
