// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { dressNote, foldCallout, startsWithTitle } from './note-dress';
import { keepReader } from './note-keep';
import { showPage, type ShownPage } from './note-page';
import type { TaskGroup } from './task-box';

const FRAME =
	'<div class="embed-title markdown-embed-title">Other</div><div class="markdown-embed-content"><div class="markdown-preview-view"></div></div>';
const ask = (classes: string, number = 1) =>
	`<span class="internal-embed ${classes}" src="Other#Part" alt="Other &gt; Part" data-ns-part="key ${number}"></span>`;

/** As the app shows it. */
async function dressed(html: string, embeds?: [string, string][], groups?: [string, TaskGroup][]) {
	return (await shown(html, embeds, groups)).element;
}

async function shown(html: string, embeds: [string, string][] = [], groups: [string, TaskGroup][] = []) {
	const element = document.createElement('div');
	const parts = [
		{ file: 'a.md', frame: '', html },
		...embeds.map(([frame, html], at) => ({ file: `${at + 1}.md`, frame, html }))
	];
	const answer = { parts, key: 'key', hash: 'h', tasks: [] };
	const dress = (nodes: DocumentFragment, shown: ShownPage, pause: () => Promise<void>) =>
		dressNote(nodes, { shown, groups: new Map(groups) }, pause);
	const { place } = await showPage(element, answer, { vault: 'v', source: '', dress });
	return { element, place };
}

it.each([
	['<div data-ns-at="key" class="mermaid">a</div>', 'pre'],
	['<pre data-ns-at="key"><code>a</code></pre>', 'pre'],
	['<table data-ns-at="key"><tbody><tr><td>a</td></tr></tbody></table>', 'table'],
	[`<p data-ns-at="key">${'ab '.repeat(20_000)}</p>`, 'p']
])('the place of the reader is on the page after it is dressed: %.40s', async (html, name) => {
	const { element, place } = await shown(`<p>x</p>${html}<div class="mermaid">b</div>`);
	expect(place?.localName).toBe(name);
	expect(element.contains(place)).toBe(true);
	expect(place!.textContent).toMatch(/^a/);
});

const task = (character: string, text: string) =>
	`<li class="task-list-item" data-task="${character}"><input class="task-list-item-checkbox" type="checkbox"${character ? ' checked=""' : ''}>${text}</li>`;

describe('tasks', () => {
	it('have a dash if they are neither open nor done', async () => {
		const list = ['', 'x', '-', '/', '!', 'd'].map((character) => task(character, 'a')).join('');
		const element = await dressed(`<ul>${list}</ul>`, [], [['!', 'open'], ['d', 'done']]);
		const boxes = [...element.querySelectorAll('input')].map((it) => (it.indeterminate ? '-' : it.checked ? 'x' : ' '));
		expect(boxes.join('')).toBe(' xx--x');
	});

	it('have a box with the name of the task, and not of those below it', async () => {
		const element = await dressed(`<ul>${task('', `Buy <b>milk</b>\n<ul>${task('x', 'whole')}</ul>`)}</ul>`);
		const names = [...element.querySelectorAll('input')].map((it) => it.getAttribute('aria-label'));
		expect(names).toEqual(['Buy milk', 'whole']);
	});
});

describe('callouts', () => {
	const callout = (closed: boolean) =>
		`<div class="callout is-collapsible${closed ? ' is-collapsed' : ''}" data-callout="note"><div class="callout-title"><div class="callout-title-inner">T</div><div class="callout-fold${closed ? ' is-collapsed' : ''}"></div></div><div class="callout-content"${closed ? ' style="display: none;"' : ''}><p>x</p></div></div>`;

	it('fold, and say whether they are open', async () => {
		const element = await dressed(callout(true));
		const [it, fold] = [element.querySelector('.callout')!, element.querySelector('.callout-fold')!];
		const content = element.querySelector<HTMLElement>('.callout-content')!;
		expect(['role', 'tabindex', 'aria-label', 'aria-expanded'].map((name) => fold.getAttribute(name))).toEqual(
			['button', '0', 'T', 'false']
		);
		foldCallout(it);
		expect([it.className, fold.className, content.style.display]).toEqual(['callout is-collapsible', 'callout-fold', '']);
		expect(fold.getAttribute('aria-expanded')).toBe('true');
		foldCallout(it);
		expect(element.querySelectorAll('.is-collapsed')).toHaveLength(2);
		expect(content.style.display).toBe('none');
	});

	it('stay as the reader left them when the page is loaded again', async () => {
		const named = (closed: boolean, title: string) => callout(closed).replace('>T<', `>${title}<`);
		const details = (isOpen: boolean) => `<details${isOpen ? ' open=""' : ''}><summary>S</summary>x</details>`;
		const page = async (...parts: string[]) => dressed(parts.join(''));
		const before = await page(named(true, 'T'), named(true, 'T'), named(true, 'U'), named(true, 'W'), named(false, 'N'), details(false));
		const keep = (old: HTMLElement, next: HTMLElement) =>
			keepReader(old, document.createElement('div'), null).ready(next, { answer: { refused: '' }, tasks: new WeakMap() }, async () => {});
		for (const at of [1, 2]) foldCallout(before.querySelectorAll('.callout')[at]);
		before.querySelector('details')!.open = true;
		// One is new, one has another title, and two are not as they were in the note.
		const after = await page(
			...[named(true, 'new'), named(true, 'T'), named(true, 'T'), named(true, 'V')],
			...[named(false, 'W'), named(true, 'N'), details(false)]
		);
		await keep(before, after);
		const folds = (element: Element) =>
			[...element.querySelectorAll('.callout')].map((it) => it.classList.contains('is-collapsed'));
		expect(folds(before)).toEqual([true, false, false, true, false]);
		expect(folds(after)).toEqual([true, true, false, true, false, true]);
		expect(after.querySelector('details')!.open).toBe(true);
		// And the next time.
		const last = await page(named(true, 'T'), named(true, 'T'), details(false));
		await keep(after, last);
		expect(folds(last)).toEqual([true, false]);
		expect(last.querySelector('details')!.open).toBe(true);
	});

	it('have a colour for each name that the library has', () => {
		const read = (path: string) => readFileSync(join(import.meta.dirname, path), 'utf8');
		const css = [...read('note.css').matchAll(/\n(\.note-page \.callout[:[][^{]*)\{\s*--callout-current: var\(--callout-(\w+)\)/g)].map(
			([, names, type]) => [type, ...[...names.matchAll(/data-callout='(\w+)'/g)].map(([, name]) => name)]
		);
		const icons = read('../../../../crates/notesmith-ofm/src/callout.rs').matchAll(/^ {8}((?:"\w+"(?: \| )?)+) => /gm);
		const rust = [...icons].map(([, names]) => [...names.matchAll(/\w+/g)].map(([name]) => name).sort());
		expect(rust).toHaveLength(12);
		expect(css.map(([, ...names]) => names.sort()).sort()).toEqual(rust.sort());
		for (const [type, ...names] of css) expect(names).toContain(type);
	});
});

describe('embeds', () => {
	it('lead to their note', async () => {
		const element = await dressed(ask('markdown-embed') + ask('markdown-embed', 2), [
			[FRAME, 'x'],
			[FRAME.replace('Other', ''), 'y']
		]);
		expect(element.querySelector('.embed-title[role=link]')?.textContent).toBe('Other');
		expect(element.querySelector('.embed-open')?.getAttribute('aria-label')).toBe('Open Other > Part');
		expect(element.querySelectorAll('[tabindex="0"]')).toHaveLength(2);
	});

	it('have a mark on the title that the library made, and on no other', async () => {
		const own = '<p class="embed-title markdown-embed-title">a</p>';
		const inEmbed = `<span class="internal-embed markdown-embed" src="a"><div class="embed-title markdown-embed-title">b</div></span>`;
		const element = await dressed(own + inEmbed + ask('markdown-embed') + own, [[FRAME, own + inEmbed]]);
		expect(element.querySelectorAll('.markdown-embed-title')).toHaveLength(6);
		expect([...element.querySelectorAll('.embed-name')].map((it) => it.textContent)).toEqual(['Other']);
	});

	it('are cards if they are not shown', async () => {
		const pdf = '<span class="internal-embed pdf-embed is-loaded" src="a.pdf#page=2" alt="a.pdf"></span>';
		const missing = '<span class="internal-embed file-embed mod-empty" src="No">“No” is not created yet.</span>';
		const element = await dressed(pdf + missing + ask('file-embed mod-generic'), [
			['<div class="file-embed-title">Deep.md</div>', '']
		]);
		expect(element.querySelector('.pdf-embed')?.textContent?.trim()).toBe('a.pdf');
		expect(element.querySelector('.mod-empty')?.getAttribute('role')).toBe('button');
		expect(element.querySelector('.mod-generic [role=link]')?.textContent).toBe('Deep.md');
	});
});

it('gives code a button, tables a box, and links the address as a hint', async () => {
	const table = (inside: string) => `<table><tbody><tr><td>${inside}</td></tr></tbody></table>`;
	const element = await dressed(
		`<pre><code>x</code></pre><div class="mermaid">a --&gt; b</div>${table(table('a'))}<a class="external-link" href="https://a.example/" aria-label="https://a.example/">text</a>`
	);
	expect(element.querySelector('.code-box > pre + button')?.getAttribute('aria-label')).toBe('Copy code');
	expect([...element.querySelectorAll('.code-box > pre > code')].map((it) => it.textContent)).toEqual(['x', 'a --> b']);
	expect(element.querySelectorAll('.table-scroll')).toHaveLength(1);
	const link = element.querySelector('a')!;
	expect([link.title, link.getAttribute('aria-label')]).toEqual(['https://a.example/', null]);
});

it('has names that no note can take', async () => {
	const names = ['note-page', 'code-box', 'table-scroll', 'embed-name', 'embed-open', 'copy-code-button'];
	const element = await dressed(`<p class="${names.join(' ')}">a</p><button class="copy-code-button">x</button>`);
	expect(element.querySelectorAll(names.map((name) => `.${name}`).join())).toHaveLength(0);
	expect(element.textContent).toBe('a');
});

it('lets the keyboard reach the links to notes', async () => {
	const element = await dressed('<a class="internal-link" data-href="b">b</a>');
	expect(element.innerHTML).toBe('<a class="internal-link" data-href="b" role="link" tabindex="0">b</a>');
});

describe('the title', () => {
	const starts = (html: string, title = 'My Note') => {
		const element = document.createElement('div');
		element.innerHTML = html;
		return startsWithTitle(element, title) !== null;
	};

	it.each([
		['<h1>My Note</h1><p>body</p>', true],
		['<h1>  MY note </h1>', true],
		['\n<h1><em>My</em> <strong>Note</strong></h1>', true],
		['<h1 data-heading="My Note">My Note</h1>', true],
		['<p>intro</p><h1>My Note</h1>', false],
		['text<h1>My Note</h1>', false],
		['<h2>My Note</h2>', false],
		['<h1>Different</h1>', false],
		['', false]
	])('%s', (html, expected) => expect(starts(html)).toBe(expected));

	it('is none without a name', () => expect(starts('<h1></h1>', '')).toBe(false));
});
