/**
 * The only way for HTML that comes from outside the app into a page.
 *
 * A note is text of anybody: a web clip, a shared vault, the answer of a remote server. It must
 * not run script, leave the window or pose as the app, so nothing here trusts what the daemon
 * rendered. `safe-html-sinks.test.ts` keeps other code from setting HTML by itself.
 */
import createDOMPurify, { type Config, type DOMPurify } from 'dompurify';
import type { TaskMutationStatus } from './api';
import { API_BASE } from './api/core';

/** The element of the page that holds a note. Styles of a note apply inside it only. */
export const NOTE_CLASS = 'note-html';

/** The daemon says here which task a checkbox is. It never gets into the page. */
const TASK_MARK = 'data-toggle-task';

/** What the renderer of notesmith-html writes and the app reads. */
const NOTE_DATA = [
	...['data-target', 'data-task', TASK_MARK],
	...['data-callout', 'data-callout-fold', 'data-fold']
];

/** Links that open another page or program. The windows of the desktop app have the same list. */
const OUTSIDE = ['http', 'https', 'mailto', 'tel', 'sms', 'obsidian', 'notesmith', 'zotero'];

/** Those, and addresses without a scheme. */
const SAFE_ADDRESS = new RegExp(
	`^(?:(?:${OUTSIDE.join('|')}):|[^a-z]|[a-z+.-]+(?:[^a-z+.\\-:]|$))`,
	'i'
);

/** No note needs more, and the time that browsers take grows with the square of these. */
const MAX_ATTRIBUTES = 200;
const MAX_UNCLOSED = 5000;
const MAX_DEPTH = 500;

/** One attribute of a tag, from where the last one ended. */
const ATTRIBUTE = /[\s/]*(?:=?[^\s/>=]+|=)(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>"'][^\s>]*))?/y;

/** Elements without an end tag, or that the next one closes. */
const CLOSED_BY_ITSELF = new Set([
	...['area', 'br', 'col', 'embed', 'hr', 'img', 'input', 'source', 'track', 'wbr'],
	...['p', 'li', 'dt', 'dd', 'tr', 'td', 'th', 'thead', 'tbody', 'tfoot', 'colgroup']
]);

const NOTE: Config = {
	USE_PROFILES: { html: true, svg: true, svgFilters: true, mathMl: true },
	ADD_TAGS: ['iframe'],
	ADD_ATTR: [...NOTE_DATA, 'allowfullscreen'],
	ADD_URI_SAFE_ATTR: NOTE_DATA,
	ALLOW_DATA_ATTR: false,
	ALLOWED_URI_REGEXP: SAFE_ADDRESS,
	// Controls that send something, open something or look like those of the app.
	FORBID_TAGS: [
		...['form', 'button', 'textarea', 'select', 'option', 'optgroup', 'datalist', 'output'],
		...['fieldset', 'legend', 'dialog', 'template', 'slot', 'map', 'area']
	],
	FORBID_ATTR: [
		...['for', 'name', 'action', 'method', 'enctype', 'accesskey', 'tabindex', 'slot', 'part'],
		...['popover', 'popovertarget', 'popovertargetaction', 'autofocus', 'contenteditable', 'nonce']
	],
	// Otherwise a `<style>` at the start would be lost.
	FORCE_BODY: true,
	RETURN_DOM: true
};

const HTML = 'http://www.w3.org/1999/xhtml';
const SVG = 'http://www.w3.org/2000/svg';

/** Elements of an SVG that use another part of the same picture. */
const SVG_REFERENCES = ['linearGradient', 'radialGradient', 'pattern', 'filter', 'textPath', 'mpath'];

const CHAT: Config = {
	ALLOWED_TAGS: [
		...['p', 'br', 'strong', 'em', 'code', 'pre', 'ul', 'ol', 'li', 'a'],
		...['h1', 'h2', 'h3', 'h4', 'h5', 'h6']
	],
	ALLOWED_ATTR: ['class', 'href', 'target', 'rel', 'role', 'tabindex', 'data-note-target'],
	ADD_URI_SAFE_ATTR: ['data-note-target', 'target', 'rel', 'tabindex'],
	ALLOW_DATA_ATTR: false,
	ALLOW_ARIA_ATTR: false,
	ALLOWED_URI_REGEXP: /^(?:https?|mailto):/i
};

const CODE: Config = { ALLOWED_TAGS: ['span'], ALLOWED_ATTR: ['class'], ALLOW_DATA_ATTR: false };

let purifier: DOMPurify | undefined;

function purify(): DOMPurify {
	purifier ??= createDOMPurify(window);
	// Without a DOM it would hand the text back as it is.
	if (!purifier.isSupported) throw new Error('This browser cannot show HTML safely.');
	return purifier;
}

/** What a click on the checkbox of a task asks for. */
export type TaskClick = { hash: string; newStatus: TaskMutationStatus };

/**
 * Puts the HTML of a note into an element of the page. A note that is too much for the browser shows
 * its `source`. Returns the checkboxes that are tasks, which are the only ones that can be clicked.
 * HTML in a note can have the mark of a task too, but not one that begins with the `taskKey`.
 */
export function showNote(
	element: Element,
	{ html, source = '', taskKey = '' }: { html: string; source?: string; taskKey?: string }
): WeakMap<Element, TaskClick> {
	const tasks = new WeakMap<Element, TaskClick>();
	const reason = tooLarge(html);
	if (reason !== null) {
		const why = document.createElement('p');
		const strong = document.createElement('strong');
		strong.textContent = `This note is shown as text, because ${reason}.`;
		why.append(strong);
		const text = document.createElement('pre');
		text.textContent = source;
		element.replaceChildren(why, text);
		return tasks;
	}
	const body = cleanNote(html, {
		page: true,
		onMark(marked, mark) {
			const [key, hash, newStatus] = mark.split(' ');
			if (!taskKey || key !== taskKey || !(marked instanceof HTMLInputElement)) return;
			tasks.set(marked, { hash, newStatus: newStatus as TaskMutationStatus });
			marked.disabled = false;
		}
	});
	// The elements themselves, as `tasks` knows them. A note can have too many for one call.
	const nodes = body.ownerDocument.createDocumentFragment();
	while (body.firstChild) nodes.append(body.firstChild);
	element.replaceChildren(nodes);
	return tasks;
}

/** A note rendered as a whole document, for the clipboard. */
export function noteDocument(html: string): string {
	const reason = tooLarge(html);
	if (reason !== null) throw new Error(`This note cannot be copied, because ${reason}.`);
	const rendered = new DOMParser().parseFromString(html, 'text/html');
	const styles = [...rendered.head.querySelectorAll('style')]
		.map((style) => style.textContent ?? '')
		.filter((css) => !/[<\\]|@import|url\(|src\(|image-set/i.test(css))
		.map((css) => `<style>${css}</style>`);
	const body = cleanNote(rendered.body.innerHTML, { page: false }).innerHTML;
	return `<!DOCTYPE html>\n<html>\n<head>\n<meta charset="utf-8">\n${styles.join('\n')}\n</head>\n<body>${body}</body>\n</html>`;
}

/** What `renderMarkdown` made of a chat message. */
export function chatHtml(html: string): string {
	return purify().sanitize(html, CHAT);
}

/** What `highlightCodeToHtml` made of a code block. */
export function codeHtml(html: string): string {
	return purify().sanitize(html, CODE);
}

/** The path of a link inside the vault or the note, or `null` when it leads elsewhere. */
export function localLink(href: string): string | null {
	// Such as `https:host`, which a base with the same scheme would take for a path.
	if (URL.canParse(href)) return null;
	const here = 'https://note.invalid';
	try {
		if (new URL(href, `${here}/note/`).origin !== here) return null;
	} catch {
		return null;
	}
	return href.trim();
}

/** For the `page` of the app, or for other programs. `onMark` gets the marks, which are taken off. */
function cleanNote(
	html: string,
	{ page, onMark }: { page: boolean; onMark?: (element: Element, mark: string) => void }
): HTMLElement {
	// `RETURN_DOM` gives a document of its own, in which nothing loads.
	const body = purify().sanitize(html, NOTE) as unknown as HTMLElement;

	for (const style of body.querySelectorAll('style')) {
		const css =
			page && style instanceof HTMLStyleElement ? noteStyles(style.textContent ?? '') : '';
		if (css) style.textContent = css;
		else style.remove();
	}
	for (const input of body.querySelectorAll('input')) {
		if (input.getAttribute('type')?.toLowerCase() !== 'checkbox') input.remove();
		// `showNote` enables those that belong to a task.
		else if (page) input.setAttribute('disabled', '');
	}
	for (const named of body.querySelectorAll('[id]')) {
		// An id becomes a property of `window`, where the app looks for the desktop shell.
		if (named.id.startsWith('__')) named.removeAttribute('id');
	}
	for (const element of body.querySelectorAll('*')) prepareAddress(element, page);
	for (const frame of body.querySelectorAll('iframe')) {
		if (!page || !prepareFrame(frame)) frame.remove();
	}
	// Styles of the note could show the key, or tell it to another site.
	for (const marked of body.querySelectorAll(`[${TASK_MARK}]`)) {
		const mark = marked.getAttribute(TASK_MARK) ?? '';
		marked.removeAttribute(TASK_MARK);
		onMark?.(marked, mark);
	}
	return body;
}

/** Why the browser would need too long for a note, or `null`. */
export function tooLarge(html: string): string | null {
	// The parser alone can take minutes, so this looks at the text first. Every place where a tag
	// could start counts, whether or not the parser would see one there.
	const open = new Map<string, number>();
	let unclosed = 0;
	let steps = 0;
	for (const { 0: tag, 1: slash, 2: name, index } of html.matchAll(/<(\/?)([a-z][^\s/>]*)/gi)) {
		const element = name.toLowerCase();
		if (slash) {
			const count = open.get(element) ?? 0;
			if (count > 0) {
				open.set(element, count - 1);
				unclosed -= 1;
			}
			continue;
		}
		if (!CLOSED_BY_ITSELF.has(element)) {
			open.set(element, (open.get(element) ?? 0) + 1);
			unclosed += 1;
			if (unclosed > MAX_UNCLOSED) return 'its elements are nested too deeply';
		}
		let end = index + tag.length;
		for (let count = 0; ; count += 1) {
			ATTRIBUTE.lastIndex = end;
			if (!ATTRIBUTE.test(html)) break;
			if (count >= MAX_ATTRIBUTES) return 'an element has too many attributes';
			end = ATTRIBUTE.lastIndex;
		}
		steps += end - index;
		if (steps > 20 * html.length + 100_000) return 'its HTML is not well formed';
	}

	const { body } = new DOMParser().parseFromString(html, 'text/html');
	const walker = document.createTreeWalker(body, NodeFilter.SHOW_ELEMENT);
	let depth = 0;
	for (;;) {
		if (walker.firstChild()) {
			depth += 1;
			if (depth > MAX_DEPTH) return 'its elements are nested too deeply';
			continue;
		}
		while (!walker.nextSibling()) {
			if (!walker.parentNode() || depth === 0) return null;
			depth -= 1;
		}
	}
}

/**
 * Only `a` of HTML is a link. In SVG and MathML other elements can be one too, any element of
 * MathML even, so an address stays only where it is known what it does.
 */
function prepareAddress(element: Element, page: boolean) {
	const isLink = element.namespaceURI === HTML && element.localName === 'a';
	for (const attribute of [...element.attributes]) {
		if (!/(?:^|:)href$/i.test(attribute.name)) continue;
		const keep =
			(isLink && attribute.name === 'href') ||
			(element.namespaceURI === SVG &&
				(element.localName === 'image' ||
					(SVG_REFERENCES.includes(element.localName) && attribute.value.startsWith('#'))));
		if (!keep) element.removeAttributeNode(attribute);
	}
	element.removeAttribute('target');
	if (isLink) prepareLink(element, page);
}

function prepareLink(link: Element, page: boolean) {
	link.removeAttribute('download');
	const href = link.getAttribute('href');
	if (href === null) return;
	const path = localLink(href);
	if (path === '') link.removeAttribute('href');
	if (path !== null) {
		if (page && !/^(?:#|$)/.test(path)) {
			// `NoteViewer` opens the note. As an address it would be a page of the app, and menus of
			// the browser would load that.
			link.setAttribute('data-path', path);
			link.setAttribute('href', '#');
		}
		return;
	}
	// `//host` means the scheme of the page, which in the desktop app is its own.
	const here = 'https://note.invalid/';
	if (!URL.canParse(href, here)) {
		// Such as `https://[`.
		link.removeAttribute('href');
		return;
	}
	const address = new URL(href, URL.canParse(href) ? undefined : here);
	const scheme = address.protocol.slice(0, -1);
	if (!OUTSIDE.includes(scheme)) {
		link.removeAttribute('href');
		return;
	}
	if (!/^https?$/.test(scheme)) return;
	if (!/^https?:\/\//i.test(href)) link.setAttribute('href', address.href);
	// The window of the app stays where it is.
	link.setAttribute('target', '_blank');
	link.setAttribute('rel', 'noopener noreferrer');
}

/** Keep a frame of another site, without a way to the window around it. */
function prepareFrame(frame: HTMLIFrameElement): boolean {
	let source: URL;
	try {
		source = new URL(frame.getAttribute('src') ?? '', 'https://note.invalid/');
	} catch {
		return false;
	}
	const own = ['https://note.invalid', location.origin, API_BASE && new URL(API_BASE).origin];
	if (source.protocol !== 'https:' || own.includes(source.origin)) return false;

	frame.setAttribute('src', source.href);
	// `allow-same-origin` is the origin of the other site. Players need it for their own storage.
	frame.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-forms allow-presentation');
	frame.setAttribute('allow', 'fullscreen; encrypted-media; picture-in-picture');
	return true;
}

/**
 * The rules of a `<style>` in a note, limited to the note. The browser parses and writes them,
 * so that no bracket or quote can end the limit early.
 */
function noteStyles(css: string): string {
	try {
		const sheet = new CSSStyleSheet();
		sheet.replaceSync(css);
		return [...sheet.cssRules].map(noteRule).join('\n');
	} catch {
		return '';
	}
}

function noteRule(rule: CSSRule): string {
	let text = '';
	if (rule instanceof CSSStyleRule) {
		if (!staysInNote(rule.selectorText)) return '';
		text = `.${NOTE_CLASS} { ${rule.selectorText} { ${rule.style.cssText} } }`;
	} else if (rule instanceof CSSMediaRule) {
		text = `@media ${rule.media.mediaText} {\n${[...rule.cssRules].map(noteRule).join('\n')}\n}`;
	} else if (rule instanceof CSSSupportsRule) {
		text = `@supports ${rule.conditionText} {\n${[...rule.cssRules].map(noteRule).join('\n')}\n}`;
	}
	// Strings can hold anything, and `</style>` in one would end the element.
	return text.includes('<') ? '' : text;
}

/**
 * Whether a selector looks only at the note, below `.note-html`. `:is(body:has(…) p)` would match
 * by what is anywhere in the page, and a picture in the rule could report it.
 */
export function staysInNote(selector: string): boolean {
	let rest = selector
		.replace(/\\[0-9a-f]{1,6}\s?|\\./gi, 'x')
		.replace(/"[^"]*"/g, '')
		.replace(/\[[^[\]]*\]/g, '');
	if (rest.includes('&')) return false;
	// From the inside out, drop what looks at one element or at its place among its siblings.
	const harmless =
		/:(?:(?:is|where|not)\([^()\s>+~|,]*(?:,\s*[^()\s>+~|,]*)*\)|nth-[a-z-]+\((?:[-+\dn\s]*|even|odd)\)|(?:lang|dir)\([^()]*\))/gi;
	for (let before = ''; before !== rest; ) {
		before = rest;
		rest = rest.replace(harmless, 'x');
	}
	return !/[()[\]"]/.test(rest);
}
