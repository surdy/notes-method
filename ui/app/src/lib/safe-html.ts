/**
 * The only way for HTML that comes from outside the app into a page.
 *
 * A note is text of anybody: a web clip, a shared vault, the answer of a remote server. It must
 * not run script, leave the window or pose as the app, so nothing here trusts what the daemon
 * rendered. `safe-html-sinks.test.ts` keeps other code from setting HTML by itself.
 */
import createDOMPurify, { type Config, type DOMPurify } from 'dompurify';
import { API_BASE } from './api/core';

/** The element of the page that holds a note. Styles of a note apply inside it only. */
export const NOTE_CLASS = 'note-html';

/** What the renderer of notesmith-html writes and `NoteViewer` reads. */
const NOTE_DATA = ['data-target', 'data-task', 'data-callout', 'data-callout-fold', 'data-fold'];

/** Addresses without a scheme, and schemes that only ever open another page or program. */
const SAFE_ADDRESS =
	/^(?:(?:https?|mailto|tel|sms|ftp|obsidian|notesmith|zotero|geo):|[^a-z]|[a-z+.-]+(?:[^a-z+.\-:]|$))/i;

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

/** The HTML of a note, for the page. */
export function noteHtml(html: string): string {
	return cleanNote(html, { styles: true, frames: true }).innerHTML;
}

/** A note rendered as a whole document, for the clipboard. */
export function noteDocument(html: string): string {
	const rendered = new DOMParser().parseFromString(html, 'text/html');
	const styles = [...rendered.head.querySelectorAll('style')]
		.map((style) => style.textContent ?? '')
		.filter((css) => !/<|@import|url\(/i.test(css))
		.map((css) => `<style>${css}</style>`);
	const body = cleanNote(rendered.body.innerHTML, { styles: false, frames: false }).innerHTML;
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
	const here = 'https://note.invalid';
	try {
		if (new URL(href, `${here}/note/`).origin !== here) return null;
	} catch {
		return null;
	}
	return href.trim();
}

function cleanNote(html: string, keep: { styles: boolean; frames: boolean }): HTMLElement {
	// `RETURN_DOM` gives a document of its own, in which nothing loads.
	const body = purify().sanitize(html, NOTE) as unknown as HTMLElement;

	for (const style of body.querySelectorAll('style')) {
		const css =
			keep.styles && style instanceof HTMLStyleElement ? noteStyles(style.textContent ?? '') : '';
		if (css) style.textContent = css;
		else style.remove();
	}
	for (const input of body.querySelectorAll('input')) {
		if (input.getAttribute('type')?.toLowerCase() !== 'checkbox') input.remove();
	}
	for (const named of body.querySelectorAll('[id]')) {
		// An id becomes a property of `window`, where the app looks for the desktop shell.
		if (named.id.startsWith('__')) named.removeAttribute('id');
	}
	for (const element of body.querySelectorAll('*')) prepareAddress(element);
	for (const frame of body.querySelectorAll('iframe')) {
		if (!keep.frames || !prepareFrame(frame)) frame.remove();
	}
	return body;
}

/**
 * Only `a` of HTML is a link. In SVG and MathML other elements can be one too, any element of
 * MathML even, so an address stays only where it is known what it does.
 */
function prepareAddress(element: Element) {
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
	if (isLink) prepareLink(element);
}

function prepareLink(link: Element) {
	link.removeAttribute('download');
	const href = link.getAttribute('href');
	if (href === null) return;
	if (localLink(href) !== null) return;
	// `//host` means the scheme of the page, which in the desktop app is its own.
	const address = new URL(href, 'https://note.invalid/');
	if (!['http:', 'https:', 'ftp:'].includes(address.protocol)) return;
	if (!/^(?:https?|ftp):\/\//i.test(href)) link.setAttribute('href', address.href);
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
		// With `&` a selector could name what is outside the note.
		if (rule.selectorText.includes('&')) return '';
		text = `.${NOTE_CLASS} { ${rule.selectorText} { ${rule.style.cssText} } }`;
	} else if (rule instanceof CSSMediaRule) {
		text = `@media ${rule.media.mediaText} {\n${[...rule.cssRules].map(noteRule).join('\n')}\n}`;
	} else if (rule instanceof CSSSupportsRule) {
		text = `@supports ${rule.conditionText} {\n${[...rule.cssRules].map(noteRule).join('\n')}\n}`;
	}
	return /<|\/\*/.test(text) ? '' : text;
}
