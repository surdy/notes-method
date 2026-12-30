/**
 * What the app adds to the page of a note: names for what can be clicked, buttons, cards, boxes that scroll. It works on
 * the elements that `note-page.ts` has cleaned, before they are shown, and never writes text of a note as HTML.
 */
import type { ShownPage } from './note-page';
import { taskBox, type TaskGroup } from './task-box';

export interface Dress {
	/** The files of the notes in the embeds, and the place of the reader. If that is an element that another one replaces, it is that one then. */
	shown: Pick<ShownPage, 'files' | 'place'>;
	/** What the vault says about statuses, by their character. */
	groups: Map<string, TaskGroup>;
}

/** Such as the names of boxes, which are read aloud. */
const LONGEST_NAME = 120;

/** As in the icons of the library. */
const ICONS = {
	copy: ['M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2Z', 'M4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2'],
	link: ['M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71', 'M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71'],
	file: ['M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z', 'M14 2v5a1 1 0 0 0 1 1h5']
};

/** `pause` lets the browser do other things, as there can be many of all of these. */
export async function dressNote(nodes: ParentNode, { shown, groups }: Dress, pause: () => Promise<void>) {
	for (const box of all<HTMLInputElement>(nodes, 'input.task-list-item-checkbox')) {
		await pause();
		const item = box.closest('li');
		const character = item?.getAttribute('data-task') || ' ';
		// The page says `checked` for all but `[ ]`.
		box.indeterminate = taskBox(character, groups.get(character)).box === 'dash';
		box.setAttribute('aria-label', (item && nameOf(item)) || 'Task');
	}
	for (const callout of all(nodes, '.callout.is-collapsible')) {
		await pause();
		startedFolded(callout);
		const title = child(callout, 'callout-title');
		const fold = title && child(title, 'callout-fold');
		if (!title || !fold) continue;
		// Not the whole title, which can have links.
		asButton(fold, nameOf(title) || 'Callout');
		fold.setAttribute('aria-expanded', String(!callout.classList.contains('is-collapsed')));
	}
	for (const link of all(nodes, 'a[aria-label]')) {
		await pause();
		// Where the link leads to. As a label it would be read instead of the text of the link.
		if (!link.title) link.title = link.getAttribute('aria-label')!;
		link.removeAttribute('aria-label');
	}
	// They have no address, so the browser takes them for text.
	for (const link of all(nodes, 'a.internal-link')) {
		await pause();
		asLink(link);
	}
	for (const back of all(nodes, 'a.footnote-backref')) back.setAttribute('aria-label', 'Back to the text');
	for (const diagram of all(nodes, '.mermaid')) {
		await pause();
		// Shown as its source, as today.
		const [block, code] = [document.createElement('pre'), document.createElement('code')];
		code.className = 'language-mermaid';
		code.textContent = diagram.textContent;
		block.append(code);
		diagram.replaceWith(block);
		if (shown.place === diagram) shown.place = block;
	}
	// The button is beside the code, or it would scroll with it.
	for (const code of all(nodes, 'pre > code')) {
		await pause();
		wrap(code.parentElement!, 'code-box').append(copyButton());
	}
	for (const table of all(nodes, 'table')) {
		await pause();
		if (!table.parentElement?.closest('table')) wrap(table, 'table-scroll');
	}
	for (const embed of all(nodes, '.internal-embed')) {
		await pause();
		dressEmbed(embed, shown.files.get(embed));
	}
	for (const box of all(nodes, 'details')) startedFolded(box);
}

function dressEmbed(embed: HTMLElement, file: string | undefined) {
	const name = embed.getAttribute('alt') || embed.getAttribute('src') || '';
	const { classList } = embed;
	if (classList.contains('mod-empty')) {
		asButton(embed);
	} else if (classList.contains('pdf-embed')) {
		// The library leaves it empty, for a viewer.
		if (embed.firstChild) return;
		const [icon, title] = [document.createElement('span'), document.createElement('div')];
		icon.className = 'file-embed-icon';
		icon.append(iconOf('file'));
		title.className = 'file-embed-title';
		title.append(icon, ` ${name}`);
		embed.append(title);
	} else if (classList.contains('markdown-embed') && file) {
		const title = child(embed, 'embed-title');
		if (!title) return;
		if (title.textContent?.trim()) {
			asLink(title);
			// It lies over the text of the note, see `note.css`. This class is none that a note can have.
			title.classList.add('embed-name');
		} else {
			// Of a section or a block. What is there begins with its own text.
			const link = document.createElement('a');
			link.className = 'embed-open';
			link.setAttribute('aria-label', `Open ${name}`);
			link.append(iconOf('link'));
			asLink(link);
			title.append(link);
		}
	} else if (file?.endsWith('.md')) {
		// A note that is too deep in others to be shown.
		const title = child(embed, 'file-embed-title');
		if (title) asLink(title);
	}
}

export function foldCallout(callout: Element) {
	const isCollapsed = callout.classList.toggle('is-collapsed');
	const title = child(callout, 'callout-title');
	const fold = title && child(title, 'callout-fold');
	fold?.classList.toggle('is-collapsed', isCollapsed);
	fold?.setAttribute('aria-expanded', String(!isCollapsed));
	const content = child(callout, 'callout-content');
	if (content) content.style.display = isCollapsed ? 'none' : '';
}

const isCallout = (box: Element) => box.classList.contains('callout');

/** What can be folded: a callout that says so, and `details`. */
export const FOLDS = '.callout.is-collapsible, details';

/** For one of these. */
export const isFolded = (box: Element) => (isCallout(box) ? box.classList.contains('is-collapsed') : !box.hasAttribute('open'));

export function foldBox(box: Element) {
	if (isCallout(box)) foldCallout(box);
	else box.toggleAttribute('open');
}

/** Opens all that `element` is folded away in. */
export function unfoldAround(element: Element) {
	for (let box = element.parentElement?.closest(FOLDS); box; box = box.parentElement?.closest(FOLDS)) {
		if (isFolded(box)) foldBox(box);
	}
}

export function foldName(box: Element): string {
	const title = isCallout(box) ? child(box, 'callout-title') : box.querySelector('summary');
	return `${box.localName} ${nameOf(title ?? box)}`;
}

/** As the note says it, which is how it is when this is asked first. */
const starts = new WeakMap<Element, boolean>();

export function startedFolded(box: Element): boolean {
	if (!starts.has(box)) starts.set(box, isFolded(box));
	return starts.get(box)!;
}

/** Whether the note starts with its own title, which is above it already. */
export function startsWithTitle(nodes: ParentNode, title: string): Element | null {
	const first = nodes.firstElementChild;
	if (first?.localName !== 'h1') return null;
	for (let node = first.previousSibling; node; node = node.previousSibling) if (node.textContent?.trim()) return null;
	const same = (text: string) => text.trim().toLowerCase();
	return title.trim() && same(first.textContent ?? '') === same(title) ? first : null;
}

function copyButton(): HTMLElement {
	const button = document.createElement('button');
	button.type = 'button';
	button.className = 'copy-code-button';
	button.title = 'Copy';
	button.setAttribute('aria-label', 'Copy code');
	button.append(iconOf('copy'));
	return button;
}

function iconOf(name: keyof typeof ICONS): SVGElement {
	const make = (element: string) => document.createElementNS('http://www.w3.org/2000/svg', element);
	const icon = make('svg');
	const look = { viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': '2', 'aria-hidden': 'true' };
	for (const [key, value] of Object.entries(look)) icon.setAttribute(key, value);
	icon.setAttribute('class', 'svg-icon');
	for (const line of ICONS[name]) {
		const path = make('path');
		path.setAttribute('d', line);
		icon.append(path);
	}
	return icon;
}

const all = <T extends HTMLElement = HTMLElement>(nodes: ParentNode, selector: string) => nodes.querySelectorAll<T>(selector);

const child = (element: Element, name: string) =>
	[...element.children].find((it): it is HTMLElement => it.classList.contains(name));

function wrap(element: Element, className: string): HTMLElement {
	const box = document.createElement('div');
	box.className = className;
	element.replaceWith(box);
	box.append(element);
	return box;
}

function asButton(element: Element, name?: string) {
	element.setAttribute('role', 'button');
	element.setAttribute('tabindex', '0');
	if (name) element.setAttribute('aria-label', name);
}

function asLink(element: Element) {
	element.setAttribute('role', 'link');
	element.setAttribute('tabindex', '0');
}

/** The start of its text, without the lists in it. */
export function nameOf(element: Element): string {
	const isList = (node: Node) => /^(?:UL|OL)$/.test(node.nodeName);
	const walker = document.createTreeWalker(element, NodeFilter.SHOW_ALL, (node) =>
		isList(node) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT
	);
	let name = '';
	// There can be many without a text.
	for (let count = 0; count < 5 * LONGEST_NAME && name.length < LONGEST_NAME && walker.nextNode(); count += 1) {
		if (walker.currentNode.nodeType === Node.TEXT_NODE) name += walker.currentNode.nodeValue;
	}
	return name.replace(/\s+/g, ' ').trim().slice(0, LONGEST_NAME);
}
