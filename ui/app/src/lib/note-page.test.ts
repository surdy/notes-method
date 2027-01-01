// @vitest-environment jsdom
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';

vi.mock('./api/core', () => ({ API_BASE: 'https://notes.example/base' }));

import { LayoutCost } from './layout-cost';
import {
	cleanPart,
	LIMITS,
	mediaAddress,
	pieceHtml,
	piecesOf,
	readPage,
	samePage,
	showPage,
	type PageAnswer,
	type PageTask
} from './note-page';
import { showNote } from './safe-html';

const FRAME =
	'<div class="embed-title markdown-embed-title">t</div><div class="markdown-embed-content"><div class="markdown-preview-view markdown-rendered"></div></div>';
const EMBED = 'internal-embed markdown-embed inline-embed is-loaded';
const ask = (number: number | string, key = 'key') =>
	`<span class="${EMBED}" src="b" alt="B" data-ns-part="${key} ${number}"></span>`;
/** A page and what is embedded in it, each as its HTML or as frame and HTML. */
const answer = (html: string, ...embeds: (string | [string, string])[]): PageAnswer => ({
	parts: [
		{ file: 'a.md', frame: '', html },
		...embeds.map((it, at) => {
			const [frame, html] = typeof it === 'string' ? [FRAME, it] : it;
			return { file: `${at + 1}.md`, frame, html };
		})
	],
	key: 'key',
	hash: 'h',
	tasks: []
});
const task = (mark: number, more: Partial<PageTask> = {}): PageTask => ({
	...{ mark, hash: `h${mark}`, alike: 1, status_char: ' ', group: 'open' },
	...more
});

async function shown(page: PageAnswer, limits: Partial<typeof LIMITS> = {}) {
	const element = document.createElement('div');
	const replace = vi.spyOn(element, 'replaceChildren');
	const result = await showPage(element, page, { vault: 'v 1', source: 'the source', limits: { ...LIMITS, ...limits } });
	// Once more if what comes later is too much.
	const isText = element.firstElementChild?.firstElementChild?.localName === 'strong' && element.lastElementChild?.localName === 'pre';
	expect(replace.mock.calls.length).toBeLessThanOrEqual(isText ? 2 : 1);
	expect(replace).toHaveBeenCalled();
	expect(element.querySelector('[data-ns-part], [data-ns-mark], [data-ns-at], [data-ns-heading]')).toBeNull();
	return { element, ...result };
}
const html = async (page: PageAnswer) => (await shown(page)).element.innerHTML;
const alone = (text: string) => html(answer(text));
/** The rules without the look at the text before. */
const cleaned = (text: string) => cleanPart(text, mediaAddress('v 1')).body;
const why = async (page: PageAnswer, limits?: Partial<typeof LIMITS>) => {
	const { element } = await shown(page, limits);
	expect(element.querySelector('pre')?.textContent).toBe('the source');
	expect(element.children).toHaveLength(2);
	return element.querySelector('strong')?.textContent;
};

describe('a page in parts', () => {
	it('has a note inside of the paragraph', async () => {
		// The shape of links/embed-notes/note-in-html-block-with-blank-lines.
		const page = answer(`<div>\n<p dir="auto">${ask(1)}</p>\n</div>`, '<p dir="auto">b</p>');
		const { element, files } = await shown(page);
		const place = element.querySelector(
			'div > p > span.markdown-embed > div.markdown-embed-content > div.markdown-preview-view'
		);
		expect(place?.innerHTML).toBe('<p dir="auto">b</p>');
		expect(element.querySelector('p > span > div.embed-title')?.textContent).toBe('t');
		expect(element.firstElementChild?.childNodes).toHaveLength(3);
		expect(files.get(place!.closest('span')!)).toBe('1.md');
	});

	it('has parts in parts, each with its file', async () => {
		const { element, files } = await shown(answer(`${ask(2)}${ask(1)}`, 'one', `two${ask(3)}`, 'three'));
		const spans = [...element.querySelectorAll('span')];
		expect(spans.map((span) => files.get(span))).toEqual(['2.md', '3.md', '1.md']);
		expect(element.textContent).toBe('ttwotthreetone');
	});

	it('has the card of a file, which is all frame', async () => {
		const card = '<div class="file-embed-title">a.zip</div>';
		expect(await html(answer(`<p>${ask(1)}</p>`, [card, '']))).toBe(
			`<p><span class="${EMBED}" src="b" alt="B">${card}</span></p>`
		);
		// Something that has no place is not shown somewhere else.
		expect((await shown(answer(ask(1), [card, 'b']))).element.textContent).toBe('');
	});

	it('leaves a placeholder empty that has no part', async () => {
		const empty = `<span class="${EMBED}" src="b" alt="B"></span>`;
		for (const [value, key] of [
			...[[2], [0], [-1], ['1 1'], ['+1'], ['1e0'], ['01x'], ['']],
			...[['1', 'other'], ['1', '']]
		] as [string, string?][]) {
			expect(await html(answer(ask(value, key), 'b')), `${key} ${value}`).toBe(empty);
		}
		// Without a key nothing counts.
		expect(await html({ ...answer(ask(1, ''), 'b'), key: '' } as PageAnswer)).toBe(empty);
		// No part in itself or in one before it, and none twice.
		expect((await shown(answer(ask(2), 'one', `two${ask(1)}${ask(2)}`))).element.textContent).toBe('ttwo');
		expect((await shown(answer(ask(1) + ask(1), 'b'))).element.textContent).toBe('tb');
		// Where the note goes has to be clear.
		for (const frame of ['', '<p>t</p>', '<div class="markdown-preview-view">x</div>']) {
			expect(await html(answer(ask(1), [frame, 'b']))).toBe(empty);
		}
		// Only what the library makes is a placeholder.
		for (const other of ['<p data-ns-part="key 1"></p>', '<span data-ns-part="key 1">x</span>']) {
			expect((await shown(answer(other, 'b'))).element.textContent).toMatch(/^x?$/);
		}
		// A frame has none.
		expect((await shown(answer(ask(1), [ask(2) + FRAME, 'b'], 'c'))).element.textContent).toBe('tb');
	});

	it('is the same if it is read in pieces', async () => {
		const item = (i: number) => `<li>${i}<ul class="task"><li>a <b title="${i}">b</b></li></ul></li>`;
		const row = (i: number) => `<tr><td>${i}</td><td><i>b</i></td></tr>`;
		const many = (count: number, one: (i: number) => string) => Array.from({ length: count }, (_, i) => one(i)).join('');
		const texts = [
			many(1500, (i) => `<p id="p${i}">a<br>b</p>\n`),
			`x<div class="callout"><ol start="3">\n${many(1500, item)}</ol></div>y`,
			`<table><thead><tr><th>h</th></tr></thead><tbody>${many(1500, row)}</tbody></table><p>after</p>`,
			`<pre><code class="language-js">${many(1500, (i) => `\n<span>${i}</span>`)}</code></pre>`,
			`<pre>${many(1500, (i) => `\n\n<b>${i}</b>`)}</pre>`,
			`<select>${many(1500, (i) => `<option>${i}</option>`)}</select>`,
			`<p><a href="#x"><b>${many(1500, (i) => `<i>${i}</i> `)}</b></a></p>`,
			`${'<div>'.repeat(300)}${many(1500, (i) => `<p>${i}</p>`)}${'</div>'.repeat(300)}`
		];
		for (const text of texts) {
			expect(piecesOf(text).length > 2, text.slice(0, 20)).toBe(!text.startsWith('<select>'));
			const whole = cleaned(text);
			expect((await shown(answer(text))).element.innerHTML === whole.innerHTML, text.slice(0, 20)).toBe(true);
		}
		// Also with an embed in each piece.
		const page = answer(`<ul>${many(1500, (i) => `<li>${ask(i + 1)}</li>`)}</ul>`, ...Array(1500).fill('<p>b</p>'));
		expect((await shown(page)).element.querySelectorAll('ul:only-child > li > span .markdown-preview-view > p')).toHaveLength(1500);
	}, 30_000);

	/** Without the directions, which the page can have instead of `auto`. */
	const plain = (element: Element) => {
		for (const it of element.querySelectorAll('[dir]')) it.removeAttribute('dir');
		// Each page has a prefix of its own.
		return element.innerHTML.replace(/ name="note-(?:\d+-)?/g, ' name="note-');
	};

	it('starts an element that goes on in the next piece with its attributes', () => {
		const text = '<div class="callout" dir="rtl"><p title="x"><b>one</b><i>two</i></p><p>three</p></div>';
		const pieces = piecesOf(text, { ...LIMITS, piece: 1 }).map((piece) => pieceHtml(text, piece));
		expect(pieces[0]).toMatch(/^<!--start--><div class="callout" dir="rtl"><p title="x"><b>one<\/b><!--end--><\/p><\/div>$/);
		expect(pieces[1]).toMatch(/^<div class="callout" dir="rtl"><p title="x"><!--start--><i>two<\/i>/);
		expect(pieces.length).toBeGreaterThan(2);
		for (const piece of pieces.slice(1)) expect(piece.startsWith('<div class="callout" dir="rtl">')).toBe(true);
	});

	/** Always the same ones. Some mistakes show in one or two of them, so these are not too many. */
	const PAGES = 3000;
	const anyPages = () => {
		let seed = 1;
		const random = (below: number) => {
			seed = Math.imul(seed ^ (seed >>> 15), 0x2c1b3c6d) + 0x9e3779b9;
			return ((seed ^ (seed >>> 13)) >>> 0) % below;
		};
		const pick = <T>(all: T[]): T => all[random(all.length)];
		// Also what the library never writes: here the browser moves elements, ends them early or starts them again.
		const names = [
			...['a', 'b', 'i', 'font', 'code', 'span', 'bdi', 'p', 'div', 'h1', 'h2', 'pre', 'ul', 'ol', 'li', 'dl', 'dd', 'dt'],
			...['table', 'thead', 'tbody', 'tr', 'td', 'th', 'caption', 'colgroup', 'button', 'details', 'summary', 'ruby', 'rt', 'rp'],
			...['blockquote', 'fieldset', 'marquee', 'slot', 'svg', 'path', 'select', 'option', 'optgroup', 'textarea', 'video'],
			...['picture', 'title', 'style', 'script', 'template', 'noscript', 'iframe', 'form', 'body', 'unknown', 'nobr', 'math']
		];
		const attributes = [
			...[' class="frontmatter"', ' class="copy-code-button"', ' class="callout nothing"', ' dir="auto"', ' title="x"'],
			...[' href="b"', ' color="red"', ' style="color: red"', ' data-ns-part="key 1"', ' data-ns-mark="key 1"', ' id="a"']
		];
		const inside: Record<string, string[]> = {
			...{ table: ['thead', 'tbody', 'tr', 'caption'], tbody: ['tr'], thead: ['tr'], tr: ['td', 'th'] },
			...{ ul: ['li'], ol: ['li'], dl: ['dt', 'dd'], select: ['option', 'optgroup'], ruby: ['rt'] }
		};
		const part = (depth: number, parent: string): string => {
			if (random(4) === 0) return pick(['x', 'y z', ' ', '\n', '\n\nx', '&lt;p&gt;', '&#1587;', 'e\u0301', '<br>', '<img alt="x">', '<input>', '<col>']);
			const name = inside[parent] && random(8) > 0 ? pick(inside[parent]) : pick(names);
			const tag = name + (random(3) === 0 ? pick(attributes) : '');
			const parts = depth > 5 ? [] : Array.from({ length: random(4) }, () => part(depth + 1, name));
			return `<${tag}>${parts.join('')}</${name}>`;
		};
		return Array.from({ length: PAGES }, () => {
			const text = Array.from({ length: 1 + random(5) }, () => part(0, '')).join('');
			return { text, piece: 1 + random(12) };
		});
	};

	// In parts, each with a limit of its own: together they take half a minute, and minutes on a busy computer.
	it.each([1, 2, 3, 4, 5, 6])('is the same with any borders of its pieces, part %i of 6', async (number) => {
		let borders = 0;
		for (const { text, piece } of anyPages().slice(((number - 1) * PAGES) / 6, (number * PAGES) / 6)) {
			borders += piecesOf(text, { ...LIMITS, piece }).length - 1;
			const element = document.createElement('div');
			await showPage(element, answer(text), { vault: 'v 1', source: '', limits: { ...LIMITS, piece } });
			expect(plain(element), `${piece} ${text}`).toBe(plain(cleaned(text)));
		}
		expect(borders).toBeGreaterThan(1000);
	}, 120_000);

	it('is the same in pieces for the pages of the corpus', async () => {
		const root = join(process.cwd(), '../../test-fixtures/obsidian-parity/captures');
		const files = readdirSync(root, { recursive: true, encoding: 'utf8' }).filter((name) => name.endsWith('.html'));
		// All of them take a minute, for which `EVERY_PAGE=1` is set.
		const all = [...new Set(files.sort().map((name) => readFileSync(join(root, name), 'utf8')))];
		const texts = process.env.EVERY_PAGE ? all : all.filter((_, at) => at % 12 === 0);
		const refused = new Set<string>();
		let borders = 0;
		for (const text of texts) {
			for (const piece of [1, 7]) {
				const limits = { ...LIMITS, piece, block: Infinity };
				try {
					borders += piecesOf(text, limits).length - 1;
				} catch {
					// Not all of them are written as the library does it.
					refused.add(text);
					break;
				}
				const element = document.createElement('div');
				await showPage(element, answer(text), { vault: 'v 1', source: '', limits });
				expect(plain(element) === plain(cleaned(text)), `${piece} ${text.slice(0, 500)}`).toBe(true);
			}
		}
		expect(refused.size).toBeLessThan(texts.length / 10);
		expect(borders).toBeGreaterThan(texts.length);
	}, 600_000);

	it('stops when another one is shown', async () => {
		const element = document.createElement('div');
		element.textContent = 'before';
		const options = { vault: 'v', source: '' };
		const stop = new AbortController();
		const first = showPage(element, answer('<p>first</p>'.repeat(50_000)), { ...options, signal: stop.signal });
		expect(element.textContent).toBe('before');
		stop.abort();
		await expect(first).rejects.toThrow('abort');
		await showPage(element, answer('second'), options);
		expect(element.textContent).toBe('second');
	});

	it('is there from its start before all of it is', async () => {
		const element = document.createElement('div');
		element.textContent = 'before';
		const texts: string[] = [];
		new MutationObserver(() => texts.push(element.textContent!)).observe(element, { childList: true });
		const now = vi.spyOn(performance, 'now');
		let time = 0;
		now.mockImplementation(() => (time += 20));
		const box = '<input type="checkbox" data-ns-mark="key 3">';
		const page = { ...answer(`<p>${box}start</p>${'<p>a</p>'.repeat(5000)}end`), tasks: [task(3)] };
		const { tasks } = await showPage(element, page as PageAnswer, { vault: 'v', source: '' });
		now.mockRestore();
		expect(texts.length).toBeGreaterThan(2);
		expect(texts.every((text) => text.startsWith('start'))).toBe(true);
		expect(texts[0]).not.toContain('end');
		expect(element.textContent).toMatch(/end$/);
		expect(element.querySelector('input')!.disabled).toBe(false);
		expect(tasks.has(element.querySelector('input')!)).toBe(true);
	});

	it('shows large embeds one after another', async () => {
		const element = document.createElement('div');
		const counts: number[] = [];
		const seen = () => counts.push(element.querySelectorAll('i').length);
		new MutationObserver(seen).observe(element, { childList: true });
		const large = `<i>x</i>${'<p>a</p>'.repeat(3000)}`;
		const page = answer([1, 2, 3, 4].map((number) => ask(number)).join(''), large, large, large, large);
		await showPage(element, page as PageAnswer, { vault: 'v', source: '' });
		// Each with all that is in it.
		expect(counts.length).toBeGreaterThan(2);
		expect(counts).toEqual([1, 2, 3, 4].slice(-counts.length));
		expect(element.querySelectorAll('p').length).toBe(4 * 3000);
	});

	it('reads only what is asked for', async () => {
		expect(await alone('a')).toBe('a');
		expect(await html(answer('a', '<not closed', `${'<b>'.repeat(9999)}`))).toBe('a');
	});

	it('takes out copy buttons and properties, with all that is in them', async () => {
		const button = '<button class="copy-code-button"><svg class="svg-icon"><path d="M0 0"></path></svg></button>';
		const properties = `<pre class="frontmatter language-yaml" style="display: none;"><code>a: 1</code>${button}</pre>`;
		expect(await alone(`${properties}<pre><code class="language-js">x</code>${button}</pre>`)).toBe(
			'<pre><code class="language-js">x</code></pre>'
		);
		expect((await shown(answer(ask(1), `${properties}b`))).element.textContent).toBe('tb');
	});
});

describe('tasks', () => {
	const box = (mark: string, type = 'checkbox') => `<input type="${type}" data-ns-mark="${mark}">`;

	it('are known by box, and by nothing that is on the page', async () => {
		const page = answer(`${box('key 3')}${box('key 9')}${box('other 4')}<input type="checkbox">`);
		const tasks = [task(3), task(4)];
		const { element, tasks: known } = await shown({ ...page, tasks } as PageAnswer);
		const boxes = [...element.querySelectorAll('input')];
		expect(boxes.map((it) => known.get(it))).toEqual([tasks[0], undefined, undefined, undefined]);
		expect(boxes.map((it) => it.disabled)).toEqual([false, true, true, true]);
	});

	it('do not count if it is not clear which one it is', async () => {
		const known = async (html: string, tasks: PageTask[], ...embeds: string[]) => {
			const { element, tasks: known } = await shown({ ...answer(html, ...embeds), tasks } as PageAnswer);
			const boxes = [...element.querySelectorAll('input, b')];
			for (const it of boxes) expect(it.matches(':enabled') && it.matches('[type=checkbox]')).toBe(known.has(it));
			return boxes.filter((it) => known.has(it)).length;
		};
		expect(await known(box('key 3'), [task(3)])).toBe(1);
		expect(await known(box('key 3') + box('key 3'), [task(3)])).toBe(0);
		expect(await known(box('key 3') + box('key 03'), [task(3)])).toBe(0);
		expect(await known(box('key 3'), [task(3), task(3, { hash: 'other' })])).toBe(0);
		expect(await known('<b data-ns-mark="key 3">x</b>', [task(3)])).toBe(0);
		expect(await known(box('key 3', 'text'), [task(3)])).toBe(0);
		// An embedded note cannot say that its box is one of this note.
		expect(await known(ask(1), [task(3)], box('key 3'))).toBe(0);
		expect(await known(box('key 3') + ask(1), [task(3)], box('key 3'))).toBe(1);
	});
});

it('knows where the reader wants to be', async () => {
	const at = (key: string, name = 'h2') => `<${name} data-ns-at="${key}">${name}</${name}>`;
	const place = async (html: string, ...embeds: string[]) => (await shown(answer(html, ...embeds))).place;
	expect((await place(`<p>a</p>${at('key')}`))?.outerHTML).toBe('<h2>h2</h2>');
	expect((await place(at('other', 'h1') + at('key') + at('key', 'h3')))?.localName).toBe('h2');
	expect(await place(at('other'))).toBeNull();
	expect(await place(ask(1), at('key'))).toBeNull();
	// Read in several pieces.
	const long = `<ol data-ns-at="key">${'<li>a</li>'.repeat(5000)}</ol>`;
	const { element, place: list } = await shown(answer(`<p>a</p>${long}`));
	expect(list).toBe(element.querySelector('ol'));
	expect(list!.childElementCount).toBe(5000);
});

it('says the direction of a long text itself', async () => {
	const long = '<p dir="auto">abc</p>'.repeat(101);
	const page = async (start: string) => (await shown(answer(`<div dir="auto">${start}${long}</div>`))).element;
	expect((await page('1. שלום abc')).firstElementChild!.getAttribute('dir')).toBe('rtl');
	expect((await page('<b dir="ltr">abc</b> שלום')).firstElementChild!.getAttribute('dir')).toBe('rtl');
	expect((await page('')).firstElementChild!.getAttribute('dir')).toBe('ltr');
	expect((await page('')).querySelector('p')!.getAttribute('dir')).toBe('auto');
});

describe('a page that is shown again', () => {
	it('is the same if only the key is another one', () => {
		const page = (key: string, html = 'x', more = {}) =>
			({ ...answer(`<input data-ns-mark="${key} 1">${html}`, 'embedded'), key, tasks: [task(1)], ...more }) as PageAnswer;
		expect(samePage(page('one'), page('two'))).toBe(true);
		expect(samePage(page('one'), page('two', 'y'))).toBe(false);
		expect(samePage(page('one'), page('one', 'x', { hash: 'other' }))).toBe(false);
		expect(samePage(page('one'), page('one', 'x', { tasks: [task(2)] }))).toBe(false);
		expect(samePage(page('one'), page('one', 'x', { parts: [] }))).toBe(false);
		const placed = (key: string) => page(key, `<p data-ns-at="${key}">x</p>`);
		expect(samePage(placed('one'), page('two', '<p>x</p>'))).toBe(true);
		expect(samePage({ refused: 'x' }, { refused: 'x' })).toBe(true);
		expect(samePage({ refused: 'x' }, page('one'))).toBe(false);
	});

	it('takes the place of the old one when all of it is ready', async () => {
		const element = document.createElement('div');
		element.innerHTML = 'old';
		const steps: string[] = [];
		const again = {
			ready: async (nodes: DocumentFragment) => void steps.push(`${element.textContent} ${nodes.childNodes.length}`),
			swap(change: () => void) {
				change();
				steps.push(String(element.childNodes.length));
			}
		};
		await showPage(element, answer('<p>x</p>'.repeat(30_000)), { vault: 'v', source: '', again });
		expect(steps[0]).toBe('old 30000');
		expect(Number(steps[1])).toBeGreaterThan(10_000);
		expect(steps.at(-1)).toBe('30000');
		await showPage(element, { refused: 'x' }, { vault: 'v', source: '', again });
		expect(element.querySelectorAll('p')).toHaveLength(1);
	});
});

describe('limits', () => {
	const depth = (count: number, inside = '') => '<div>'.repeat(count) + inside + '</div>'.repeat(count);

	it('show a page that is too much as text', async () => {
		expect(await why({ refused: 'its <b>HTML</b> is too much' })).toBe(
			'This note is shown as text, because its <b>HTML</b> is too much.'
		);
		expect(await why(answer('<p>a</p>'.repeat(50)), { nodes: 99 })).toContain('too many elements');
		// Together, also of parts that are fine alone.
		const many = '<p>a</p>'.repeat(30);
		expect(await why(answer(ask(1) + ask(2), many, many), { nodes: 99 })).toContain('too many elements');
		expect(await why(answer(depth(501)))).toContain('nested too deeply');
		const attributes = Array.from({ length: 101 }, (_, i) => ` a${i}=""`).join('');
		expect(await why(answer(`<p${attributes}></p>`))).toContain('too many attributes');
	});

	it('show all of a very long source, with a button for more', async () => {
		const element = document.createElement('div');
		const text = () => element.querySelector('pre')!.textContent!;
		const source = 'a line\n'.repeat(1_300_000);
		await showPage(element, { refused: 'x' }, { vault: 'v', source });
		expect(text().length).toBeGreaterThanOrEqual(4_000_000);
		expect(text().length).toBeLessThan(source.length);
		for (let count = 0; element.querySelector('button'); count += 1) {
			expect(count).toBeLessThan(5);
			const before = text().length;
			element.querySelector('button')!.click();
			await vi.waitFor(() => expect(text().length === source.length || element.querySelector('button') !== null).toBe(true), 20_000);
			expect(text().length).toBeGreaterThan(before);
		}
		expect(text() === source).toBe(true);
	}, 60_000);

	it('show a line that is hard to lay out in stretches', async () => {
		const element = document.createElement('div');
		const source = `one\ntwo ${'\u0301'.repeat(100_000)}`;
		await showPage(element, { refused: 'x' }, { vault: 'v', source });
		const pre = element.querySelector('pre')!;
		expect(pre.textContent === source).toBe(true);
		expect(pre.children.length).toBeGreaterThan(20);
		expect(element.querySelector('button')).toBeNull();
	});

	it('show the source as it is', async () => {
		const element = document.createElement('div');
		const source = `\n\n${'a line\n\n  another\n'.repeat(50_000)}\n${'x'.repeat(300_000)}\n\nend`;
		await showPage(element, { refused: 'x' }, { vault: 'v', source });
		expect(element.querySelector('pre')!.textContent === source).toBe(true);
		expect(element.querySelector('button')).toBeNull();
	});

	it('refuse what a browser would have to do in one go', async () => {
		const table = (rows: number) => `<table><tbody>${`<tr>${'<td>x</td>'.repeat(5)}</tr>\n`.repeat(rows)}</tbody></table>`;
		const log = '2026-01-02 03:04:05 INFO a line of a log, as programs write them\n';
		for (const text of [
			`<select>${'<option>x</option>'.repeat(125_001)}</select>`,
			`<svg>${'<path></path>'.repeat(250_001)}</svg>`,
			`<img alt="${'x'.repeat(10_000_001)}">`,
			'<ruby>x<rt>y</rt></ruby>'.repeat(8100)
		]) {
			expect(await why(answer(text)), text.slice(0, 50)).toContain('one of its blocks is too large');
			expect(await why(answer(ask(1), text)), text.slice(0, 50)).toContain('one of its blocks is too large');
		}
		expect(() => piecesOf(table(45_000), { ...LIMITS, nodes: Infinity })).toThrow('one of its tables is too large');
		expect(() => piecesOf(`<ul>${'<li>x</li>'.repeat(10_001)}</ul>`)).toThrow('one of its lists is too long');
		// Large, but such notes there are.
		for (const text of [
			...[table(16_000), `<pre><code>${log.repeat(1024 * 16)}</code></pre>`, `<p>${'Some words. '.repeat(100_000)}</p>`],
			...[`<ul>${'<li>x</li>'.repeat(10_000)}</ul>`, `<img src="data:image/png;base64,${'A'.repeat(5_000_000)}">`],
			`<pre>${'x'.repeat(1_000_000)}</pre>`,
			`<div>${`<p>${'Some words. '.repeat(20)}</p>`.repeat(40_000)}</div>`
		]) {
			expect(() => piecesOf(text), text.slice(0, 50)).not.toThrow();
		}
	}, 60_000);

	it('weigh the letters that are there, and words over other elements', async () => {
		const large = /one of its (blocks|tables) is too large/;
		// Much less than usual, and still far more than what people write.
		const limits = { block: 6000, work: 2_000_000 };
		for (const text of [
			`<p>a${'\u0301'.repeat(20_000)}</p>`,
			`<p>a${'<b>\u0301</b>'.repeat(9000)}</p>`,
			`<p>${'e&#769;'.repeat(9000)}</p>`,
			`<p>${'&#1587; '.repeat(60_000)}</p>`,
			`<p>${'<i>\u0633\u0644</i>'.repeat(2000)}</p>`,
			`<p>${'a\u05d0'.repeat(4000)}</p>`,
			`<p>${'<span>x</span>'.repeat(10)}${`<span>${'x'.repeat(90_000)}</span>`.repeat(5)}</p>`,
			`<input placeholder="${'\u0633'.repeat(3000)}">`,
			`<p style="text-transform: capitalize">${'some words '.repeat(12_500)}</p>`,
			`<table style="letter-spacing: 1px"><tbody>${`<tr><td>${'x '.repeat(1000)}</td></tr>`.repeat(60)}</tbody></table>`
		]) {
			expect(await why(answer(text), limits), text.slice(0, 50)).toMatch(large);
			expect(await why(answer(ask(1), text), limits), text.slice(0, 50)).toMatch(large);
		}
		const words = `<p>${'a\u0633\u0644\u0627\u0645'.repeat(100)}</p>`;
		expect(await why(answer(`<div>${words.repeat(2000)}</div>`), { work: 1_000_000 })).toContain('it takes too long to lay it out');
		// As people write.
		for (const text of [
			`<p>${'Tie\u0302\u0301ng Vie\u0323\u0302t '.repeat(1500)}</p>`,
			`<p>${'\u0646\u0635\u0651 \u0639\u0631\u0628\u064a '.repeat(2000)}</p>`,
			`<p>${'\u05d0\u05d1 ab '.repeat(3000)}</p>`,
			`<p>${'字'.repeat(50_000)}</p>`,
			`<p>${'aGVsbG8+d29ybGQvZm9v'.repeat(5000)}</p>`
		]) {
			expect((await shown(answer(text))).element.querySelector('strong'), text.slice(0, 50)).toBeNull();
		}
	});

	it('refuse no page of the corpus, and part none', async () => {
		const root = join(process.cwd(), '../../test-fixtures/obsidian-parity/captures');
		const files = readdirSync(root, { recursive: true, encoding: 'utf8' }).filter((name) => name.endsWith('.html'));
		expect(files.some((name) => name.includes('unicode-emoji'))).toBe(true);
		for (const file of files) {
			const element = document.createElement('div');
			element.innerHTML = readFileSync(join(root, file), 'utf8');
			const cost = new LayoutCost(LIMITS.block, LIMITS.work, (what) => {
				throw new Error(`${file}: ${what}`);
			});
			await cost.count(element, async () => {});
			cost.endLine();
			// Nobody writes 10,000 emphases in one line, or thousands of marks on one letter.
			if (!/(?:nested-emphases-10000|unicode-combining)\.html$/.test(file)) expect(cost.long, file).toHaveLength(0);
		}
	}, 120_000);

	it('let the browser do other things while many texts are looked at', async () => {
		// Each pause is due.
		let time = 0;
		const clock = vi.spyOn(performance, 'now').mockImplementation(() => (time += 1000));
		const pauses = vi.spyOn(globalThis, 'MessageChannel');
		try {
			// The last one is too much, so none is cleaned.
			const texts = [...Array.from({ length: 50 }, (_, at) => `<p>${at}</p>`), '<b></b>'.repeat(1000)];
			const page = answer(texts.map((_, at) => ask(at + 1)).join(''), ...texts);
			const { element } = await shown(page, { nodes: 900 });
			expect(element.textContent).toContain('it has too many elements');
			expect(pauses.mock.calls.length).toBeGreaterThan(50);
		} finally {
			clock.mockRestore();
			pauses.mockRestore();
		}
	});

	it('add only some players at once', async () => {
		const players = document.createElement('div');
		let count = 0;
		vi.spyOn(players, 'getBoundingClientRect').mockImplementation(() => {
			const { length } = players.querySelectorAll('audio');
			expect(length - count).toBeLessThan(20);
			count = length;
			return new DOMRect();
		});
		await showPage(players, answer('<audio></audio>'.repeat(100)), { vault: 'v', source: '' });
		expect(count).toBeGreaterThan(80);
	}, 30_000);

	it('add a long element to the page stretch by stretch', async () => {
		const items = (from: number) => Array.from({ length: 4000 }, (_, at) => `<li>${from + at} <b>b</b></li>`).join('');
		const text = `<ol>${items(0)}<li><ul>${items(5000)}</ul>after</li>${items(10_000)}</ol><p>end</p>`;
		const element = document.createElement('div');
		const seen: number[] = [];
		const texts: string[] = [];
		vi.spyOn(element, 'getBoundingClientRect').mockImplementation(() => {
			seen.push(element.querySelectorAll('*').length);
			texts.push(element.textContent!);
			return new DOMRect();
		});
		await showPage(element, answer(`<div>${ask(1)}</div>`, text), { vault: 'v', source: '' });
		expect(element.querySelector('.markdown-preview-view')!.innerHTML === text).toBe(true);
		expect(seen.length).toBeGreaterThan(2);
		for (const [at, count] of seen.entries()) expect(count - (seen[at - 1] ?? 0)).toBeLessThan(11_000);
		// From the start to the end, so nothing that is there is moved by what comes.
		for (const some of texts) expect(element.textContent!.startsWith(some)).toBe(true);
	});

	it('show only so many players', async () => {
		const player = '<video src="/api/v/v%201/file/a.mp4"></video>';
		const { element } = await shown(answer(player.repeat(3) + ask(1), player), { players: 2 });
		expect(element.querySelectorAll('video')).toHaveLength(2);
		expect(element.textContent).toBe('a.mp4ta.mp4');
		const named = await shown(answer(player.replace('a.mp4', 'a%20b%2Fc.mp4?k=proof/x')), { players: 0 });
		expect(named.element.textContent).toBe('a b/c.mp4');
	});

	it('show only so many gradients', async () => {
		const styles = async (style: string, gradients: number) => {
			const text = `<p style="color: red; ${style}">a</p>`;
			const { element } = await shown(answer(text.repeat(2) + ask(1), text), { gradients });
			return [...element.querySelectorAll('p[style]')].map((it) => it.getAttribute('style')!.includes('gradient')).join();
		};
		const plain = 'background: linear-gradient(red, rgb(0 0 0 / 50%))';
		expect(await styles(plain, 24)).toBe('true,true,false');
		expect(await styles(plain, 36)).toBe('true,true,true');
		for (const more of ['background: repeating-conic-gradient(red, blue 1deg)', 'background: linear-gradient(red, blue) 0 0 / 1px 1px']) {
			expect(await styles(more, 101)).toBe('false,false,false');
			expect(await styles(more, 204)).toBe('true,true,false');
		}
		const { element } = await shown(answer(`<p style="${plain}">a</p>`), { gradients: 0 });
		expect(element.querySelector('p')!.hasAttribute('style')).toBe(false);
		expect(element.textContent).toBe('a');
	});

	it('show columns only in so many others', async () => {
		const inside = (inner: string) => `<div style="columns: 2"><p style="column-gap: 1px">a</p>${inner}</div>`;
		const embedded = `<div style="color: red; Column-Count : 3">b<b style="columns: 2">c</b></div>`;
		const { element } = await shown(answer(inside(inside(ask(1))) + inside(''), embedded));
		const styles = [...element.querySelectorAll('div, b')].map((it) => it.getAttribute('style')).filter((it) => it !== null);
		expect(styles).toEqual(['columns: 2', 'columns: 2', 'color: red', 'columns: 2']);
		expect(element.querySelectorAll('b[style]')).toHaveLength(0);
		expect(element.querySelectorAll('p[style="column-gap: 1px"]')).toHaveLength(3);
	});

	it('take columns off that would take too long, the inner ones first, and leave the text', async () => {
		const styles = async (...texts: string[]) => {
			const { element } = await shown(answer(texts.join('')));
			const whole = document.createElement('div');
			whole.innerHTML = texts.join('');
			expect(element.textContent === whole.textContent).toBe(true);
			return [...element.querySelectorAll('div')].map((it) => it.getAttribute('style'));
		};
		const box = (inner: string, more = '') => `<div style="columns: 4">${`<div style="color: red; columns: 4${more}">${inner}</div>`}</div>`;
		const [both, one, none] = [['columns: 4', 'color: red; columns: 4'], ['columns: 4', 'color: red'], [null, 'color: red']];
		const paragraph = `<p>${'Some words of a text that goes on. '.repeat(15)}</p>`;
		const rows = (count: number) => `<table><tbody>${'<tr><td>one</td><td>two</td><td>three</td></tr>'.repeat(count)}</tbody></table>`;
		// As people write: an article of 100 KB, and lists, tables and images.
		expect(await styles(box(paragraph.repeat(190)))).toEqual(both);
		const image = '<img alt="" src="/none">';
		const mixed = `<ul>${'<li>some words in it</li>'.repeat(300)}</ul>${rows(100)}${image.repeat(200)}<h2>A title</h2>`;
		expect(await styles(box(mixed + paragraph))).toEqual(both);
		// The same is less work in fewer columns.
		expect(await styles(box(paragraph.repeat(1500)))).toEqual(one);
		expect(await styles(box(paragraph.repeat(6000)))).toEqual(none);
		// A table is much more, and others in it are more with each.
		expect(await styles(box(rows(1800)))).toEqual(none);
		const nested = (depth: number, inner = 'a') => '<table><tbody><tr><td>'.repeat(depth) + inner + '</td></tr></tbody></table>'.repeat(depth);
		expect(await styles(box(nested(4).repeat(10)))).toEqual(both);
		expect(await styles(box(nested(14).repeat(10)))).not.toEqual(both);
		expect(await styles(box('<hr>'.repeat(25_000)))).toEqual(none);
		// Between the columns too, and however small they are.
		expect(await styles(`<div style="columns: 4">${nested(12, '<div style="columns: 4">a</div>')}</div>`)).toEqual(['columns: 4', null]);
		const small = `<div style="columns: 4">${nested(8)}</div>`;
		expect((await styles(small.repeat(20))).at(-1)).toBe('columns: 4');
		expect((await styles(small.repeat(60))).at(-1)).toBeNull();
		const letters = `<p>${'x'.repeat(10_000)}</p>`.repeat(15);
		// Where there is little room, each letter can have a line.
		expect(await styles(box(`<p style="max-width: 1px">a</p>${letters}`))).toEqual(both);
		expect(await styles(box(`<section style="word-break: break-all; max-width: 1px">${letters}</section>`))).toEqual(one);
		const medium = box(paragraph.repeat(1200));
		expect(await styles(medium, medium, medium)).toEqual([...one, ...one, ...none]);
		// All of the page together: the last ones, and what comes after them if it is small.
		const large = box(paragraph.repeat(300));
		expect(await styles(large, large, large, large, box('a'))).toEqual([...both, ...both, ...both, ...one, ...both]);
		expect(await styles(...Array.from({ length: 12 }, () => `<div style="columns: 4">${paragraph.repeat(1000)}</div>`))).toContain(null);
	}, 60_000);

	it('take columns off that are higher than a browser can count', async () => {
		const inColumns = async (inner: string) => {
			const { element } = await shown(answer(`<div style="columns: 4">${inner}</div>`));
			return element.firstElementChild!.hasAttribute('style');
		};
		const large = (style: string, inner: string) => `<div style="font-size: 1000px"><p style="${style}">${inner}</p></div>`;
		for (const [style, count] of [['font-size: 1em', 14_000], ['font-size: 120%', 12_000], ['font-size: 50em', 1400], ['font: 5000%/10 serif', 210], ['line-height: 10', 2100]] as const) {
			expect(await inColumns(large(style, 'x '.repeat(count))), style).toBe(false);
			expect(await inColumns(large(style, 'x '.repeat(count / 2))), style).toBe(true);
		}
		expect(await inColumns(large('', '<b style="display: block; padding: 50em">x</b>'.repeat(210)))).toBe(false);
		expect(await inColumns('<img alt="" src="/none">'.repeat(21_000))).toBe(false);
		expect(await inColumns(`<p style="font-family: a1000000px; color: #100000; min-height: 100px">${'x '.repeat(20_000)}</p>`)).toBe(true);
		// The letters that are around the columns.
		const { element } = await shown(answer(`<div style="font-size: 1000px"><p style="columns: 4">${'x '.repeat(14_000)}</p></div>`));
		expect(element.querySelector('p')!.hasAttribute('style')).toBe(false);
	}, 60_000);

	it('do without kerning where it would make lines slow', async () => {
		const isSlow = async (html: string) => (await shown(answer(html))).element.hasAttribute('data-slow-letters');
		const inColumns = (inner: string) => `<div style="columns: 4"><p style="columns: 4">${inner}</p></div>`;
		for (const word of ['W ', 'T ', 'AVA ', 'AV', '11', '<b>W</b> ']) {
			// With elements it is parted, and little is in each block.
			if (!word.startsWith('<')) expect(await isSlow(inColumns(word.repeat(1500))), word).toBe(true);
			expect(await isSlow(`<p style="max-width: 65px">${word.repeat(10_000)}</p>`), word).toBe(true);
			expect(await isSlow(inColumns(word.repeat(50))), word).toBe(false);
			expect(await isSlow(`<p>${word.repeat(500)}</p>`), word).toBe(false);
		}
		expect(await isSlow(`<p>${'W '.repeat(47_000)}</p>`)).toBe(true);
		for (const text of ['W W W<br>', 'Some words of a text that goes on. ', 'это слово и я ', '\u0628\u0639\u0636 ', '字', 'W<br>', 'WHO TOLD YOU THAT THEY ARE HERE? ']) {
			expect(await isSlow(inColumns(text.repeat(text === 'W W W<br>' ? 700 : 3000))), text).toBe(false);
		}
		expect(await isSlow(inColumns(`<b>${'W '.repeat(20)}</b>`) + `<p>${'W '.repeat(20)}</p>`.repeat(5000))).toBe(false);
		expect(await isSlow(`<pre>${'W '.repeat(47_000)}</pre>`)).toBe(false);
		// It is of the page that is shown.
		const element = document.createElement('div');
		for (const html of [inColumns('W '.repeat(3000)), 'a']) await showPage(element, answer(html), { vault: 'v', source: '' });
		expect(element.hasAttribute('data-slow-letters')).toBe(false);
	});

	it('leave a paragraph whole where something says in which order its letters are', async () => {
		const text = 'a '.repeat(10_000);
		const cases = [
			(inner: string) => `<p style="font-variant: small-caps; unicode-bidi: plaintext">${inner}</p>`,
			(inner: string) => `<p><bdo dir="rtl">${inner}</bdo></p>`,
			(inner: string) => `<p style="font-variant: small-caps">${inner}<bdi>x</bdi></p>`,
			(inner: string) => `<div style="unicode-bidi: isolate"><p style="font-variant: small-caps">${inner}</p></div>`,
			(inner: string) => `<span style="font-variant: small-caps">${inner}</span><bdi>x</bdi>`,
			(inner: string) => `<bdi><p style="font-variant: small-caps">${inner}</p></bdi>`
		];
		for (const [at, html] of cases.entries()) {
			const show = async (inner: string) => {
				const { element } = await shown(answer(html(inner)));
				// Not refused, however long it is.
				expect(element.textContent!.replace(/x$/, '') === inner, `${at}`).toBe(true);
				expect(element.querySelector('p div, span div'), `${at}`).toBe(null);
			};
			await show(text);
			// Text in no element comes in several calls, and the first one does not know of a `<bdi>` in the next.
			if (at !== 4) await show(text.repeat(10));
			// In columns it would be slow, so those go.
			const columns = async (inner: string) => {
				const { element } = await shown(answer(`<div style="columns: 4"><div style="columns: 4">${html(inner)}</div></div>`));
				expect(element.querySelector('p div, span div'), `${at}`).toBe(null);
				return element.querySelectorAll('[style*="columns"]').length;
			};
			expect(await columns(text), `${at}`).toBe(0);
			expect(await columns(text.slice(0, 2000)), `${at}`).toBe(2);
		}
		// Each paragraph is slow for itself, so as many letters in short ones cost little.
		const short = await shown(answer(`<div style="columns: 4"><div style="columns: 4">${cases[0](text.slice(0, 500)).repeat(40)}</div></div>`));
		expect(short.element.querySelectorAll('[style*="columns"]').length).toBe(2);
		// Much Arabic is parted for its letters. That the small capitals are slow does not count for the blocks either.
		const arabic = '\u0628\u0639\u0636 '.repeat(60_000);
		const { element: parted } = await shown(answer(cases[2](arabic)));
		expect(parted.textContent === `${arabic}x`).toBe(true);
		const usual = await shown(answer(`<p>${arabic}<bdi>x</bdi></p>`));
		const blocks = usual.element.querySelectorAll('p div').length;
		expect(blocks).toBeGreaterThan(2);
		expect(parted.querySelectorAll('p div').length).toBe(blocks);
		// Others on the page are parted.
		const others = ['unicode-bidi: normal', 'direction: rtl'].map((style) => `<p style="font-variant: small-caps; ${style}">${text.repeat(2)}</p>`);
		const inLine = ['unicode-bidi: normal', 'unicode-bidi:normal;direction:rtl', 'direction: rtl'].map(
			(style) => `<p style="font-variant: small-caps"><i style="${style}">${text.repeat(2)}</i></p>`
		);
		const { element } = await shown(answer(cases[2](text) + others.join('') + inLine.join('')));
		expect([...element.querySelectorAll('p')].map((it) => it.querySelector('div') !== null)).toEqual([false, true, true, true, false, false]);
	}, 60_000);

	it('take letters of a style that is not known to be harmless for slow ones', async () => {
		const page = async (style: string, text: string) => (await shown(answer(`<div style="columns: 4"><p style="columns: 4; ${style}">${text}</p></div>`))).element;
		const text = 'a '.repeat(3000);
		for (const style of ['color: red', 'font-size: 8px', 'text-align: right', 'hyphens: manual', 'white-space: nowrap', 'line-height: 2', 'margin-left: 1px', 'text-decoration: underline']) {
			const element = await page(style, text);
			expect(element.hasAttribute('data-slow-letters'), style).toBe(false);
			expect(element.querySelector('p div'), style).toBe(null);
		}
		for (const style of ['text-transform: uppercase', 'font: 16px serif', 'font-family: serif', 'letter-spacing: 1px', 'Font-Kerning: normal']) {
			const element = await page(style, text);
			expect(element.hasAttribute('data-slow-letters'), style).toBe(true);
			// Without kerning, they are as fast as others, but for spacing in WebKit.
			if (!style.includes('spacing')) expect(element.querySelector('p div'), style).toBe(null);
		}
		for (const style of ['font-variant: small-caps', 'font-variant: small-caps; font-family: serif', 'font: small-caps 16px serif', 'font-variant-caps: unicase', 'hyphens: auto', 'text-shadow: 1px 1px red', 'direction: rtl', 'white-space: pre-wrap']) {
			const element = await page(style, text);
			// Parted, and still in both levels of columns.
			expect(element.querySelectorAll('p div').length, style).toBeGreaterThan(2);
			expect(element.querySelectorAll('[style*="columns"]').length, style).toBe(2);
			expect(element.textContent, style).toBe(text);
		}
		// Also what is around it, and what is in it.
		const inCapitals = `<div style="columns: 4"><div style="columns: 4"><div style="font-variant: small-caps"><p>${text}</p></div></div></div>`;
		expect((await shown(answer(inCapitals))).element.querySelectorAll('p div').length).toBeGreaterThan(2);
		// In no columns only small capitals take longer, and for other scripts all that is unsure.
		for (const style of ['direction: ltr; text-indent: 2em', 'hyphens: auto', 'white-space: pre-wrap']) {
			const inNone = async (text: string) => {
				const { element } = await shown(answer(`<p style="${style}">${text}</p>`));
				// Not refused.
				expect(element.textContent === text, style).toBe(true);
				return element.querySelectorAll('p div').length;
			};
			expect(await inNone('Some ordinary words of a paragraph. '.repeat(8000)), style).toBe(0);
			expect(await inNone('\u0628\u0639\u0636 '.repeat(12_000)), style).toBeGreaterThan(2);
		}
		// In little room, but in no columns, it is parted more often, and nothing is refused.
		for (const box of ['max-width: 65px', 'color: red']) {
			const { element } = await shown(answer(`<div style="${box}"><p style="font-variant: small-caps">${text.repeat(17)}</p></div>`));
			expect(element.textContent, box).toBe(text.repeat(17));
			expect(element.querySelectorAll('p div').length, box).toBeGreaterThan(box.startsWith('max') ? 8 : 2);
		}
		const { element } = await shown(answer(`<table><tbody><tr><td style="font-variant: small-caps">${text.repeat(17)}</td></tr></tbody></table>`));
		expect(element.textContent).toBe(text.repeat(17));
		expect((await page('font-variant: small-caps', 'Some words. '.repeat(20))).querySelector('p div')).toBe(null);
	});

	it('do without kerning also where a style of the note insists on it', async () => {
		const styles = async (html: string) => [...(await shown(answer(html))).element.querySelectorAll('[style*="font"]')].map((it) => it.getAttribute('style'));
		const slow = `<div style="columns: 4"><p style="columns: 4">${'W '.repeat(3000)}</p></div>`;
		const own = ['font-kerning: normal !important', 'FONT: 16px serif ! Important', 'font-size: 9px'].map((it) => `<p style="${it}">a</p>`);
		const none = '; font-kerning: none !important';
		const expected = ['font-kerning: normal !important' + none, 'FONT: 16px serif ! Important' + none, 'font-size: 9px'];
		expect(await styles(own.join('') + slow)).toEqual(expected);
		expect(await styles(slow + own.join(''))).toEqual(expected);
		expect(await styles(own[0])).toEqual(['font-kerning: normal !important']);
		// The first one is in the page before it is known.
		const more = `<p>${'some words '.repeat(200)}</p>`.repeat(2000);
		expect(await styles(own[0] + more + slow)).toEqual([expected[0]]);
	});

	it('count some elements as more', () => {
		expect(() => piecesOf('<p><video></video></p>'.repeat(6_000))).toThrow('too many elements');
		expect(() => piecesOf('<details></details>'.repeat(60_000))).toThrow('too many elements');
	});

	it('refuse text that a browser has to repair', async () => {
		for (const text of [
			...['<p>', '</p>', '<b><i></b></i>', '<br></br>', '<P></P>', '<p', '<p >x</p>', '<p/>', '<p a=b></p>'],
			...["<p a='b'></p>", '<p a="<"></p>', '<p a="b"c="d"></p>', '<!-- x -->', '<!doctype html>', '<?a>'],
			...['a < b', '<p a="b></p>', '<p\na="b"></p>', '<a-b></a-b>']
		]) {
			expect(await why(answer(text)), text).toMatch(/not well formed/);
			expect(await why(answer(ask(1), text)), text).toMatch(/not well formed/);
		}
	});

	it('count what a browser starts again', async () => {
		// Each `div` ends the paragraph, and the browser starts all of the others in it anew.
		const fonts = Array.from({ length: 300 }, (_, i) => `<font size="${i}">`);
		const text = `<p>${fonts.join('')}${'<div>x</div>'.repeat(3000)}${'</font>'.repeat(300)}</p>`;
		expect(() => piecesOf(text)).toThrow('too many elements');
	});

	it('show a note as a link that would be too deep', async () => {
		const page = answer(depth(300, ask(1)), depth(150, ask(2)), depth(60, 'deep'));
		const { element } = await shown(page);
		const [first, second] = element.querySelectorAll('span');
		expect(first.querySelector('.markdown-preview-view > div')).not.toBeNull();
		expect(second.innerHTML).toBe('<a class="internal-link" data-href="b">B</a>');
	});

	it('take a linear time', async () => {
		const start = performance.now();
		for (const text of [
			'<p a="'.repeat(200_000),
			`<p ${'a '.repeat(500_000)}`,
			'<'.repeat(1_000_000),
			`<p style="width: ${'1'.repeat(1900)}x"></p>`.repeat(500),
			`<p style="color: ${'a('.repeat(900)}"></p>`.repeat(500),
			`<p style="${'width:1px;'.repeat(190)}"></p>`.repeat(500)
		]) {
			await shown(answer(text));
		}
		expect(performance.now() - start).toBeLessThan(10_000);
	});
});

describe('readPage', () => {
	const read = (body: BodyInit, limits: Partial<typeof LIMITS> = {}) =>
		readPage(new Response(body), { ...LIMITS, ...limits });

	it('reads an answer', async () => {
		const page = { ...answer('ä "\\" [,{', 'b'), tasks: [task(1)] };
		expect(await read(JSON.stringify(page))).toEqual({ ...page, headings: [] });
		expect(await read('{"refused": "too much HTML", "more": 1}')).toEqual({ refused: 'too much HTML' });
	});

	it('stops at one that is endless', async () => {
		let pulled = 0;
		const cancel = vi.fn();
		const piece = new TextEncoder().encode('{"parts": "'.padEnd(1000, 'x'));
		const body = new ReadableStream({ pull: (it) => (it.enqueue(piece), void (pulled += 1)), cancel });
		expect(await read(body, { bytes: 100_000 })).toEqual({ refused: 'it is too large' });
		expect(pulled).toBeLessThan(110);
		expect(cancel).toHaveBeenCalled();
	});

	it('counts values before they are made', async () => {
		const parse = vi.spyOn(JSON, 'parse');
		for (const text of ['[],'.repeat(2_000_000), '{"\\"":['.repeat(700_000), '1,'.repeat(3_000_000)]) {
			expect(await read(`[${text}`)).toEqual({ refused: 'it has too many parts' });
		}
		expect(parse).not.toHaveBeenCalled();
		parse.mockRestore();
		const page = answer('', ...Array<string>(9).fill('b'));
		expect(await read(JSON.stringify(page), { parts: 9 })).toEqual({ refused: 'it has too many embedded notes' });
		const tasks = [task(1), task(2)];
		expect(await read(JSON.stringify({ ...page, tasks }), { tasks: 1 })).toEqual({ refused: 'it has too many tasks' });
	});

	it('refuses what is no answer', async () => {
		const page = { ...answer('a'), tasks: [task(1)] };
		for (const other of [
			...[null, [], 1, 'x', {}, { ...page, parts: [] }, { ...page, parts: {} }, { ...page, key: 1 }],
			...[{ ...page, hash: null }, { ...page, tasks: null }, { ...page, parts: [{ file: 'a', html: 'b' }] }],
			...[{ ...page, tasks: [null] }, { ...page, tasks: [{ ...task(1), group: 'x' }] }],
			...[{ ...page, tasks: [task(1.5)] }, { refused: 1 }]
		]) {
			await expect(read(JSON.stringify(other)), JSON.stringify(other)).rejects.toThrow('no page');
		}
		await expect(read('{')).rejects.toThrow();
		await expect(read(new Uint8Array([0x22, 0xff, 0x22]))).rejects.toThrow();
	});
});

describe('the rules for a part', () => {
	it('keep what the library writes', async () => {
		for (const text of [
			'<h1 data-heading="a: b" dir="auto">a: b</h1>',
			'<p dir="auto"><a class="tag">#x</a> <mark data-highlight="">y</mark></p>',
			'<div data-callout-metadata="" data-callout-fold="-" data-callout="tip" class="callout is-collapsible is-collapsed"><div class="callout-title" dir="auto"><div class="callout-icon"><svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-flame"><path d="M8 14"></path><circle cx="1" cy="2" r="3"></circle><rect x="1" y="2" width="3" height="4" rx="1"></rect></svg></div><div class="callout-title-inner">T</div></div><div class="callout-content" style="display: none"><p>B</p></div></div>',
			'<span class="internal-embed is-loaded file-embed mod-empty" src="javascript: a" alt="b">“b”</span>',
			'<sup data-footnote-id="fnref-1-0" class="footnote-ref" id="fnref-1-0"><a class="footnote-link" data-footref="1" href="#fn-1-0">1</a></sup>',
			'<pre><code class="language-c++ is-loaded">a &lt; b</code></pre>',
			'<div class="math math-block is-loaded">a &amp; b</div>',
			'<table style="overflow-x: auto"><tbody><tr><td align="left" colspan="2">a</td></tr></tbody></table>'
		]) {
			expect(await alone(text)).toBe(text);
		}
	});

	it('keep the HTML people write in notes', async () => {
		for (const text of [
			'<details open=""><summary>More</summary>a<br>b</details>',
			'<kbd>Ctrl</kbd><sub>1</sub><u>x</u><font color="red">y</font><center>z</center>',
			'<select><option selected="">a</option></select><textarea>b</textarea>',
			'<input type="text" value="a: b" placeholder="c"><progress value="3" max="10"></progress>',
			'<button type="button">b</button><label>l</label><ol start="3" type="a"><li>x</li></ol>'
		]) {
			expect(await alone(text)).toBe(text);
		}
	});

	it('take out what is of no use', async () => {
		for (const [text, expected] of [
			['<iframe src="https://video.example/"></iframe>a', 'a'],
			['<style>p { color: red }</style>a', 'a'],
			['<math><mi>x</mi></math>a', 'a'],
			['<form action="https://site.example/"><input type="text"></form>', '<input type="text">'],
			['<dialog open="">a</dialog><slot>b</slot>', 'ab'],
			['<p popover="" tabindex="1" slot="a" accesskey="x" contenteditable="" data-x="y" onclick="z">a</p>', '<p>a</p>'],
			['<p tabindex="0">a</p><p tabindex="-1">b</p>', '<p tabindex="0">a</p><p tabindex="-1">b</p>'],
			['<p tabindex="01">a</p><p tabindex="-2">b</p><p tabindex="">c</p>', '<p>a</p><p>b</p><p>c</p>'],
			['<img id="createElement" name="x"><b name="x">a</b>', '<img id="createElement"><b>a</b>'],
			['<a name="title">a</a><a name="__TAURI__">b</a><a name="requestIdleCallback">c</a>', '<a name="title">a</a><a>b</a><a>c</a>'],
			['<label for="setting">a</label>', '<label>a</label>'],
			['<video autoplay="" crossorigin="" poster="/x"></video>', '<video></video>'],
			['<input type="password"><input type="file"><input type="image">', '<input type="text">'.repeat(3)],
			['<button type="submit" formaction="/x">b</button>', '<button type="button">b</button>'],
			['<b id="__TAURI__">b</b><b id="__x">c</b>', '<b>b</b><b>c</b>'],
			...['title', 'name', 'links', 'images', 'part', 'location', 'body', 'forms', 'cookie'].map((id) => {
				const heading = `<h2 id="${id}">a</h2><a href="#${id}">up</a>`;
				return [heading, heading];
			}),
			['<b id="notesmithCaptures">b</b><b id="requestIdleCallback">c</b><b id="captures">d</b>', '<b>b</b><b>c</b><b id="captures">d</b>'],
			['<svg><text>a</text><a href="https://site.example/"><path d="M0"></path></a><use href="#a"></use><style>x</style></svg>', '<svg width="24" height="24">a</svg>'],
			['<svg><svg><path d="M0"></path></svg><circle r="1"></circle></svg>', '<svg width="24" height="24"><circle r="1"></circle></svg>'],
			['<svg width="9999" height="9999" fill="url(#a)" class="sidebar"></svg>', '<svg width="24" height="24"></svg>']
		]) {
			expect(await alone(text), text).toBe(expected);
		}
	});

	it('give names a prefix, another one for each page', async () => {
		const radio = '<input type="radio" name="companion-memory-access">';
		const page = answer(radio + ask(1), radio + '<input name=""><input name="__TAURI__"><details name="cookie">x</details>');
		const pages = [await shown(page), await shown(page)].map(({ element }) => {
			const names = [...element.querySelectorAll('[name]')].map((it) => it.getAttribute('name')!);
			expect(names).toHaveLength(4);
			// The same group as before, within the page.
			expect(names[0]).toMatch(/^note-\d+-companion-memory-access$/);
			expect(names[1]).toBe(names[0]);
			expect(names[2]).toMatch(/^note-\d+-__TAURI__$/);
			expect(names[3]).toMatch(/^note-\d+-cookie$/);
			return names[0];
		});
		expect(pages[0]).not.toBe(pages[1]);
	});

	it('say themselves what a site hears of the page', async () => {
		for (const policy of ['', ' referrerpolicy="unsafe-url"']) {
			expect(cleaned(`<img${policy} src="https://site.example/a.png">`).querySelector('img')!.getAttribute('referrerpolicy')).toBe('no-referrer');
			const link = cleaned(`<a${policy} href="https://site.example/">x</a>`).querySelector('a')!;
			expect(link.hasAttribute('referrerpolicy')).toBe(false);
			expect(link.rel).toContain('noreferrer');
		}
	});

	it('lose nothing for a name that only looks like one of the app', () => {
		const page = '<div class="Frontmatter">a</div><button class="Copy-Code-Button">b</button><i id="FN-1">c</i>';
		expect(cleaned(page).textContent).toBe('abc');
		expect(cleaned(page).querySelector('i')!.id).toBe('FN-1');
		const own = '<div class="x frontmatter">a</div><button class="copy-code-button">b</button>c';
		expect(cleaned(own).textContent).toBe('c');
	});

	it('keep only classes that they know', async () => {
		const classes = 'cm-editor math sidebar language-x lucide-x lucide-X svelte-1 ns-highlighted-code callout-note';
		expect(await alone(`<p class="${classes}">a</p><p class="wikilink">b</p>`)).toBe(
			'<p class="math language-x lucide-x">a</p><p>b</p>'
		);
	});

	it('are not slow to refuse a style', () => {
		const start = performance.now();
		for (const part of ['a ', 'é ', '"a" ', '1px ', 'a/', "'a'", '1e1', '+1', 'color(']) {
			expect(cleaned(`<p style="font: ${part.replaceAll('"', '&quot;').repeat(300)}(">`).firstElementChild!.hasAttribute('style')).toBe(false);
		}
		expect(performance.now() - start).toBeLessThan(1000);
	});

	it('keep the same styles as the library', () => {
		const style = (text: string, tag = 'p') =>
			cleaned(`<${tag} style="${text.replaceAll('"', '&quot;')}">`).firstElementChild!.getAttribute('style');
		const lines = readFileSync(join(process.cwd(), '../../crates/notesmith-ofm/src/styles.txt'), 'utf8').split('\n');
		const listed = (start: string) => lines.filter((it) => it.startsWith(start)).map((it) => it.slice(start.length));
		// The declarations are the same, but the app always writes `; ` between them.
		const plain = (text: string) => text.split(';').map((it) => it.trim()).filter(Boolean).join('; ');
		const [stay, high, go] = ['= ', '^ ', '- '].map(listed);
		expect(stay.length + high.length + go.length).toBeGreaterThan(200);
		for (const text of stay) {
			expect(style(text), text).toBe(plain(text));
			expect(style(`${text};position:fixed`), text).toBe(plain(text));
		}
		for (const text of high) {
			for (const tag of ['img', 'video', 'audio', 'hr', 'input', 'progress', 'meter']) expect(style(text, tag), text).toBe(text);
			expect(style(text), text).toBeNull();
		}
		// The library reads these, and writes them without `\` and comments. The app takes only what is written then.
		const read = listed('~ ').map((it) => it.split(' => '));
		expect(read.length).toBeGreaterThan(50);
		for (const [text, written] of read) {
			expect(style(written), text).toBe(written || null);
			expect(style(text) ?? '', text).not.toContain('\\');
		}
		// The library takes this one from a note, but writes it itself.
		const goes = go.filter((it) => it !== 'display: none');
		for (const text of [...goes, "font-family: 'a\nb'", 'color: \u212a', 'c\u212aolor: red', 'mar\u0131gin: 0', 'color: \u00a0red']) {
			expect(style(text), text).toBeNull();
			expect(style(text, 'img'), text).toBeNull();
			expect(style(`color: red; ${text}`), text).toBe('color: red');
		}
	});

});

describe('links', () => {
	const link = (attributes: string) => alone(`<a ${attributes}>x</a>`);

	it('to notes have a name and no address', async () => {
		for (const name of ['b', 'a: b#c', 'javascript:run()', '../x', 'a--&gt;b', '&lt;/style']) {
			expect(await link(`data-href="${name}" href="${name}" class="internal-link" target="_blank" rel="noopener nofollow"`)).toBe(
				`<a class="internal-link" data-href="${name}">x</a>`
			);
		}
		for (const path of ['b.md', '/app/settings', '?apiBase=https://x.example', '../a.md#b']) {
			expect(await link(`href="${path}"`)).toBe(`<a data-href="${path}">x</a>`);
		}
		// The class says that a click opens a note, and the name is what the reader sees when pointing at it.
		expect(await link('data-href="b" href="https://site.example/"')).not.toContain('data-href');
		expect(await link('class="internal-link" href="https://site.example/"')).not.toContain('internal-link');
		expect(await alone('<p data-href="b" href="c">x</p>')).toBe('<p>x</p>');
	});

	it('go nowhere if they are no address', async () => {
		for (const href of ['https://[', '//[', 'http://a:b', '//%', 'mailto', 'https://']) {
			expect(await link(`href="${href}"`), href).not.toMatch(/ href="[^#]*\[| target=/);
		}
		expect(await link('href="https://["')).toBe('<a>x</a>');
	});

	it('lead out of the app only by a scheme of the list, as in the old page', async () => {
		for (const href of [
			...['https://site.example/a', '//site.example/a', '/\\site.example/a', 'https:site.example/a'],
			...[' http://127.0.0.1:9/', 'mailto:a@b.example', 'tel:1', 'sms:1', 'obsidian://open', 'zotero://x'],
			...['notesmith://x', 'file:///etc', 'ftp://a.example/', 'about:blank', 'x1:y', 'ms-settings:x'],
			...['javascript:run()', 'JaVaScRiPt:run()', '\u0001javascript:run()', 'vbscript:x', 'blob:https://a/1'],
			...['data:text/html,x', 'notesmith-app://localhost/app/settings', '#part', '']
		]) {
			const old = document.createElement('div');
			showNote(old, { html: `<a href="${href}">x</a>` });
			const [was, is] = [old, cleaned(`<a href="${href}">x</a>`)].map((it) => {
				const { href, target, rel } = it.querySelector('a')!;
				return { href, target, rel: target && rel };
			});
			expect(is, href).toEqual(was);
		}
	});
});

describe('images, sound and films', () => {
	const image = (src: string) => cleaned(`<img src="${src}">`).querySelector('img')!;

	it('come from the daemon only if they are files of the vault', async () => {
		const own = 'https://notes.example/base/api/v/v%201/file/';
		for (const src of ['/api/v/v%201/file/a/b%20c.png?1', `${own}a/b%20c.png?1`]) {
			expect(image(src).outerHTML).toBe(`<img src="${own}a/b%20c.png?1" crossorigin="anonymous" referrerpolicy="no-referrer">`);
		}
		for (const src of [
			...['/api/v/other/file/a.png', '/api/v/v%201/notes/a.md', '/api/v/v%201/file/../notes/a.md'],
			...['/api/v/v%201/file/%2e%2e/notes/a.md', '/api/shutdown', '/', 'a.png', '', '#', '?x'],
			...['https://notes.example/', 'https://notes.example/base/api/v/other/file/a', `${location.origin}/x`],
			...['https://me@notes.example/base/api/v/v%201/file/a.png', 'HTTPS://NOTES.example:443/base/x'],
			...['//notes.example/base/api/x', '/\\notes.example/base/api/x', 'https:/base/api/x', 'https:x']
		]) {
			expect(image(src).outerHTML, src).toBe('<img>');
		}
	});

	it('come from the web without a question', async () => {
		expect(image('https://site.example/a.png').outerHTML).toBe('<img src="https://site.example/a.png" referrerpolicy="no-referrer">');
		expect(image('data:image/png;base64,AAAA').outerHTML).toBe('<img src="data:image/png;base64,AAAA" referrerpolicy="no-referrer">');
		for (const src of ['data:text/html,x', 'data:,x', 'javascript:run()', 'blob:https://a/1', 'file:///a.png', 'ftp://a/b']) {
			expect(image(src).outerHTML, src).toBe('<img>');
		}
		const sets: [string, boolean][] = [
			['https://site.example/a.png 2x', true],
			['https://site.example/a.png, http://site.example/b.png 300w', true],
			['https://site.example/a.png, /api/shutdown 2x', false],
			['https://site.example/a.png,https://notes.example/base/api/x 2x', false],
			['/api/v/v%201/file/a.png', false],
			['//notes.example/x', false],
			['https://site.example/a.png 2x (a, b)', false]
		];
		for (const [set, isKept] of sets) {
			const { srcset } = cleaned(`<img srcset="${set}">`).querySelector('img')!;
			expect(srcset, set).toBe(isKept ? set : '');
		}
	});

	it('have the question on the player', async () => {
		const text = '<video controls=""><source src="/api/v/v%201/file/a.mp4" type="video/mp4"></video>';
		expect(cleaned(text).innerHTML).toBe(
			'<video controls="" crossorigin="anonymous"><source type="video/mp4" src="https://notes.example/base/api/v/v%201/file/a.mp4"></video>'
		);
		expect(cleaned('<audio src="data:audio/ogg,x"></audio>').innerHTML).toBe('<audio src="data:audio/ogg,x"></audio>');
		expect(cleaned('<audio src="data:image/png,x"></audio>').innerHTML).toBe('<audio></audio>');
	});
});

describe('headings', () => {
	const heading = (mark: string, text = 'h', name = 'h2') => `<${name} data-ns-heading="${mark}">${text}</${name}>`;

	it('are known by their marks, but only those of the note itself', async () => {
		const html = `${heading('key 3', 'a')}<blockquote>${heading('key 9', 'b')}</blockquote>${heading('other 4')}${heading('key 9', 'c')}${ask(1)}`;
		const { headings } = await shown(answer(html, heading('key 5')));
		expect([...headings].map(([mark, { textContent }]) => [mark, textContent])).toEqual([
			[3, 'a'],
			[9, 'b']
		]);
	});

	it('come with the answer, if the daemon knows them', async () => {
		const read = (more: object) => readPage(new Response(JSON.stringify({ ...answer('a'), ...more })));
		const headings = [{ mark: 3, level: 2, text: 'a' }];
		expect(await read({ headings })).toMatchObject({ headings });
		expect(await read({})).toMatchObject({ headings: [] });
		for (const wrong of [{ ...headings[0], level: 7 }, { ...headings[0], mark: '3' }, { mark: 3, level: 2 }, null]) {
			await expect(read({ headings: [wrong] })).rejects.toThrow('no page');
		}
		const most = Array.from({ length: LIMITS.headings + 5 }, (_, mark) => ({ mark, level: 1, text: '' }));
		expect((await read({ headings: most })) as object).toHaveProperty('headings.length', LIMITS.headings);
		expect(await read({ hit: { column: 1, before: 3 } })).toMatchObject({ hit: { before: 3 } });
		expect(await read({ hit: { column: 1, before: null } })).toMatchObject({ hit: { before: null } });
		expect(await read({})).not.toHaveProperty('hit');
	});
});
