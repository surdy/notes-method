import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import type * as NotePage from '../src/lib/note-page';
import { Busy, LONGEST_GAP, type Load } from './busy';
import { CALL, HOSTILE } from './hostile';

type Shown = Window & { ran?: number; seen: string[]; notePage: typeof NotePage };

const FRAME =
	'<div class="embed-title markdown-embed-title">t</div><div class="markdown-embed-content"><div class="markdown-preview-view"></div></div>';
const ask = (number: number, key = 'key') =>
	`<section><span class="internal-embed markdown-embed" data-ns-part="${key} ${number}"></span></section>`;

/** `notesmith-ofm` escapes what is not its own, so these get through the first look at the text. */
const HOSTILE_IN_PARTS = [
	...['class', 'id', 'name', 'title', 'data-href', 'data-task'].map(
		(name) => `<b ${name}="&quot;&gt;&lt;img src=x onerror=${CALL}&gt;">x</b>`
	),
	`<p onclick="${CALL}" onmouseover="${CALL}">handlers</p>`,
	`<img src="/none" onerror="${CALL}">`,
	`<img src="/api/shutdown"><img srcset="/api/shutdown 2x"><video src="/api/shutdown"></video>`,
	`<audio controls=""><source src="/api/shutdown" onerror="${CALL}"></audio>`,
	`<details open="" ontoggle="${CALL}"><summary>s</summary></details>`,
	`<input type="text" autofocus="" onfocus="${CALL}">`,
	`<svg onload="${CALL}"><animate attributeName="x" onbegin="${CALL}" dur="1s"></animate></svg>`,
	`<svg><a href="https://other.example/svg"><rect width="99" height="20"></rect></a></svg>`,
	`<iframe src="javascript:parent.ran=1"></iframe><iframe src="/app/agent-harness"></iframe>`,
	`<object data="/none"></object><script>${CALL}</script><template><p>x</p></template>`,
	`<form action="https://other.example/form"><button type="submit">send</button></form>`,
	`<style>body { display: none !important } p { background: url(https://other.example/css) }</style>`,
	`<b style="background: url(https://other.example/style)">style</b>`,
	`<b id="__TAURI__">x</b><b id="seen">x</b><b name="notePage">x</b>`,
	...['script:x', 'https://other.example/', '/app/settings', '?apiBase=https://other.example', 'b.md']
		.concat('javascript:' + CALL, 'java&#10;script:' + CALL, 'data:text/html,x')
		.map((href) => `<a class="internal-link" href="${href}" data-href="note">link</a>`),
	`<a href="javascript:${CALL}">script</a><a href="/app/settings">settings</a>`,
	`<label for="outside">label</label><button popovertarget="outside">popover</button>`,
	`<div style="position: fixed; inset: 0; z-index: 9999; background: red" class="sidebar fixed">cover</div>`,
	`<p style="margin: -500px; width: 9999px">over</p>`,
	...[
		'background: u\\72l(https://other.example/a)',
		"background: \\75\\72\\6c('https://other.example/b')",
		'background: url(/**/https://other.example/c)',
		"list-style: \\55RL('https://other.example/d') inside; display: list-item",
		'p\\6fsition: fixed; inse\\74: 0',
		'position/**/: fixed; /**/inset: 0; z-index/**/: 9',
		"font-family: '\\27; position: fixed; inset: 0; a: '",
		'color: red/*; */; position: fixed',
		'm\\61rgin: -500px; margin-left: \\2d 500px; transform/**/: scale(9)',
		'width: 9999\\70x; columns: 99 1px; columns: 4 9999px'
	].map((style) => `<p style="${style}">escaped</p>`),
	`<math><mi href="https://other.example/math">x</mi></math>`,
	`<input type="checkbox" class="box" data-ns-mark="key 1"><input type="checkbox" class="box" data-ns-mark="other 1">`,
	ask(1),
	ask(1, 'other')
];

async function open(page: Page) {
	// The dev server compiles the module for the first page that needs it.
	test.setTimeout(90_000);
	const outside: string[] = [];
	await page.context().route(/other\.example|\/none$|\/api\/shutdown/, (route) => {
		outside.push(route.request().url());
		return route.fulfill({ status: 404, body: '' });
	});
	await page.goto('/app/agent-harness');
	await page.evaluate(async () => {
		const it = window as unknown as Shown;
		const file = '/app/src/lib/note-page.ts';
		it.notePage = await import(/* @vite-ignore */ file);
		document.body.innerHTML = '<input type="checkbox" id="outside"><div class="note-html" style="overflow-wrap: anywhere"></div>';
		it.seen = [];
		// What a style of the note could tell others.
		new MutationObserver((changes) => {
			for (const node of changes.flatMap((change) => [change.target, ...change.addedNodes])) {
				const text = node instanceof Element ? node.outerHTML : '';
				if (/data-ns-|key \d/.test(text)) it.seen.push(text);
			}
		}).observe(document.body, { subtree: true, childList: true, attributes: true });
	});
	return outside;
}

/** The first text is the note, the others are embedded in it. */
const show = (page: Page, texts: string[], frame = FRAME) =>
	page.evaluate(
		async ({ texts, frame }) => {
			const { showPage } = (window as unknown as Shown).notePage;
			const parts = texts.map((html, at) => ({ file: `${at}.md`, frame: at ? frame : '', html }));
			const tasks = [{ mark: 1, hash: 'h', alike: 1, status_char: ' ', group: 'open' as const }];
			const element = document.querySelector('.note-html')!;
			const shown = await showPage(element, { parts, key: 'key', hash: 'h', tasks }, { vault: 'v', source: 'the source' });
			return [...element.querySelectorAll('input')].map((box) => shown.tasks.has(box));
		},
		{ texts, frame }
	);

async function expectHarmless(page: Page, outside: string[]) {
	const address = page.url();
	const note = page.locator('.note-html');
	for (const link of await note.locator('a, button, label').all()) {
		const target = await link.evaluate((it) => (it as HTMLAnchorElement).href ?? '');
		expect(target).toBe('');
		// Pictures and films that are not found move what is below them, and the click can miss the window.
		await expect(() => link.click({ force: true, timeout: 2000 })).toPass({ timeout: 20_000 });
	}
	await page.waitForTimeout(300);
	const state = await page.evaluate(() => {
		const { ran, seen } = window as unknown as Shown;
		return {
			...{ ran, seen, isShell: '__TAURI__' in window },
			isClicked: document.querySelector<HTMLInputElement>('#outside')!.checked,
			hasMarks: !!document.querySelector('[data-ns-part], [data-ns-mark]'),
			fixed: [...document.querySelectorAll('.note-html *')].filter(
				(it) => getComputedStyle(it).position !== 'static'
			).length
		};
	});
	expect(state).toEqual({
		...{ ran: undefined, seen: [], isShell: false, isClicked: false, hasMarks: false, fixed: 0 }
	});
	expect(outside).toEqual([]);
	expect(page.url()).toBe(address);
	expect(page.context().pages()).toHaveLength(1);
	expect(page.frames()).toHaveLength(1);
	await expect(page.locator('body')).toBeVisible();
}

test('a hostile note that is embedded does nothing, and changes nothing around it', async ({ page }) => {
	const outside = await open(page);
	const good = `<p id="first">before</p>${HOSTILE_IN_PARTS.map((_, at) => ask(at + 1)).join('')}<p id="last">after</p>`;
	const box = '<input type="checkbox" data-ns-mark="key 1">';
	const known = await show(page, [box + good, ...HOSTILE_IN_PARTS]);
	expect(known[0]).toBe(true);
	expect(known.slice(1)).not.toContain(true);
	const note = page.locator('.note-html');
	await expect(note.locator('.markdown-preview-view')).toHaveCount(HOSTILE_IN_PARTS.length);
	await expect(note.locator('> #first')).toHaveText('before');
	await expect(note.locator('> #last')).toHaveText('after');
	await expect(note.locator('> section > span > .markdown-embed-content > .markdown-preview-view')).toHaveCount(
		HOSTILE_IN_PARTS.length
	);
	await expect(note.locator('input[type=checkbox]:enabled')).toHaveCount(1);
	await expectHarmless(page, outside);
});

test('a bad daemon can do no more, in the note and in the frame', async ({ page }) => {
	const outside = await open(page);
	const texts = [...HOSTILE, ...HOSTILE_IN_PARTS];
	for (const text of texts) {
		await show(page, [text, text]);
		await show(page, [ask(1), 'x'], FRAME + text);
	}
	await expectHarmless(page, outside);
	await show(page, [HOSTILE_IN_PARTS.slice(0, -2).join(''), 'x']);
	await expect(page.locator('.note-html a').first()).toBeVisible();
	await expectHarmless(page, outside);
});

test('the rules hold without the look at the text before', async ({ page }) => {
	const outside = await open(page);
	await page.evaluate((texts) => {
		const { cleanPart, mediaAddress } = (window as unknown as Shown).notePage;
		const note = document.querySelector('.note-html')!;
		for (const text of [...texts, ...texts.map((it) => `<table><p>${it}`), texts.join('')]) {
			const section = document.createElement('section');
			section.append(...cleanPart(text, mediaAddress('v')).body.childNodes);
			note.append(section);
		}
	}, [...HOSTILE, ...HOSTILE_IN_PARTS]);
	await expectHarmless(page, outside);
});

test('a style that the library wrote without comments and escapes is what the browser read', async ({ page }) => {
	const outside = await open(page);
	const list = readFileSync(join(process.cwd(), '../../crates/notesmith-ofm/src/styles.txt'), 'utf8');
	const lines = list.split('\n').filter((it) => it.startsWith('~ '));
	const pairs = lines.map((it) => it.slice(2).split(' => '));
	const { others, count } = await page.evaluate((pairs) => {
		let count = 0;
		const others = pairs.filter(([style, written]) => {
			const [before, after] = [style, written].map((it) => {
				const element = document.createElement('p');
				element.setAttribute('style', it);
				return element.style;
			});
			count += after.length;
			return [...after].some((name) => after.getPropertyValue(name) !== before.getPropertyValue(name));
		});
		return { others, count };
	}, pairs);
	expect(others).toEqual([]);
	expect(count).toBeGreaterThan(50);
	const signs: Record<string, string> = { '&': '&amp;', '"': '&quot;', '<': '&lt;', '>': '&gt;' };
	const escaped = (it: string) => it.replace(/[&"<>]/g, (sign) => signs[sign]);
	await show(page, [pairs.flat().map((it) => `<p style="${escaped(it)}">a</p>`).join('')]);
	await expect(page.locator('.note-html p')).toHaveCount(2 * pairs.length);
	await expectHarmless(page, outside);
});

test('an embed is inside of its paragraph', async ({ page }) => {
	await open(page);
	await show(page, [`<div><p>${ask(1).replace(/<.?section>/g, '')}</p></div>`, '<p>b</p>']);
	const place = page.locator('.note-html > div > p > span > div > .markdown-preview-view');
	await expect(place.locator('> p')).toHaveText('b');
	await expect(page.locator('.note-html p')).toHaveCount(2);
});

test('pictures of the vault say which page asks', async ({ page }) => {
	await open(page);
	const asked: Record<string, string | undefined>[] = [];
	await page.route(/a\.png/, async (route) => {
		asked.push(await route.request().allHeaders());
		await route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg"/>' });
	});
	await show(page, ['<img src="/api/v/v/file/a.png"><img src="https://site.example/a.png">']);
	await expect.poll(() => asked.length).toBe(2);
	const [own, other] = await page.locator('.note-html img').all();
	await expect(own).toHaveAttribute('crossorigin', 'anonymous');
	await expect(other).not.toHaveAttribute('crossorigin');
});

test('no element of a note takes the place of something on `document` or `window`', async ({ page }) => {
	await open(page);
	const { changed, missing, refused, counts } = await page.evaluate(() => {
		const { cleanPart, mediaAddress, ELEMENTS } = (window as unknown as Shown).notePage;
		// It is on `window` itself.
		document.querySelector('#outside')!.remove();
		const owners = [document, window].map((owner) => {
			// Svelte has some on `window` that throw.
			const read = (name: string) => {
				try {
					return (owner as unknown as Record<string, unknown>)[name];
				} catch {
					return undefined;
				}
			};
			const names = new Set<string>();
			for (let it: object | null = owner; it; it = Object.getPrototypeOf(it)) for (const name of Object.getOwnPropertyNames(it)) names.add(name);
			const before = new Map([...names].map((name) => [name, read(name)]));
			// Not such as an object that is made for each question.
			return { read, before, stable: new Set([...names].filter((name) => Object.is(before.get(name), read(name)))) };
		});
		const names = new Set(['x', ...owners.flatMap(({ before }) => [...before.keys()])]);
		const note = document.querySelector('.note-html')!;
		const isVoid = /^(?:br|col|hr|img|input|source|wbr)$/;
		const isInTable = /^(?:caption|col|colgroup|tbody|td|tfoot|th|thead|tr)$/;
		const properties = Object.getOwnPropertyNames(document).join();
		const [changed, missing, refused]: string[][] = [[], [], []];
		for (const name of names) {
			// Each of them with an id, a name, and both.
			const html = ELEMENTS.map((tag) =>
				[`id="${name}"`, `name="${name}"`, `id="${name}" name="${name}"`, `id="${name}" name="other"`]
					.map((attributes) => `<div>${isInTable.test(tag) ? '<table>' : ''}<${tag} ${attributes}>${isVoid.test(tag) ? '' : `</${tag}>`}</div>`)
					.join('')
			).join('');
			let body: Element;
			try {
				({ body } = cleanPart(html, mediaAddress('v')));
			} catch {
				// They take that place in the document in which they are cleaned, and then the note is not shown.
				refused.push(name);
				continue;
			}
			if (name === 'x') missing.push(...ELEMENTS.filter((tag) => body.querySelectorAll(`${tag}#x`).length < 3));
			note.replaceChildren(...body.childNodes);
			for (const { read, before, stable } of owners) {
				// A new one on `window` does no harm. `prepare` knows those that the app looks for.
				if (!before.has(name)) continue;
				const value = read(name);
				// Such as `lastModified`, which is the time.
				const isText = typeof value === 'string' && typeof before.get(name) === 'string';
				const isOfNote = (value instanceof Element && note.contains(value)) || (value instanceof HTMLCollection && !stable.has(name));
				if (isOfNote || (stable.has(name) && !isText && !Object.is(before.get(name), value))) changed.push(name);
			}
			if (Object.getOwnPropertyNames(document).join() !== properties) changed.push(`property for ${name}`);
		}
		note.replaceChildren();
		return { changed, missing, refused, counts: owners.map(({ stable }) => stable.size) };
	});
	expect(missing).toEqual([]);
	// In WebKit, and `notesmith-ofm` takes such names off.
	expect(refused.filter((name) => name !== 'body')).toEqual([]);
	expect(Math.min(...counts)).toBeGreaterThan(200);
	expect(changed).toEqual([]);
});

test('a page of a bad daemon cannot keep the browser busy', async ({ page }) => {
	await open(page);
	const fonts = Array.from({ length: 300 }, (_, i) => `<font size="${i}">`).join('');
	const texts: Record<string, string> = {
		deep: '<div>'.repeat(50_000),
		attributes: `<p${Array.from({ length: 100_000 }, (_, i) => ` a${i}=""`).join('')}></p>`,
		again: `<p>${fonts}${'<div>x</div>'.repeat(100_000)}${'</font>'.repeat(300)}</p>`,
		links: `<a href="#x">${'<div><a href="#y">x</a></div>'.repeat(100_000)}</a>`,
		tables: '<table><tbody><tr><td>'.repeat(120) + '</td></tr></tbody></table>'.repeat(120),
		misplaced: `<table>${'<b>x</b>'.repeat(150_000)}</table>`,
		styles: `<p style="${'width: 1px;'.repeat(180)}">x</p>`.repeat(3000)
	};
	for (const [name, text] of Object.entries(texts)) {
		const start = Date.now();
		await show(page, [text]);
		expect(Date.now() - start, name).toBeLessThan(20_000);
	}
});

/**
 * The most that comes to the page in one go, if it can be parted. `note-page.ts` adds 10,000 before a pause, but while drawing is
 * slow it pauses less often. Without pauses it would be up to 400,000.
 */
const PARTED = 60_000;

function expectShort({ most, gap }: Load, name: string, limit = PARTED, longest = LONGEST_GAP) {
	expect.soft(most, name).toBeGreaterThan(0);
	expect.soft(most, name).toBeLessThan(limit);
	// Without the limits and without parting them it is 3 to 100 seconds.
	expect.soft(gap, name).toBeLessThan(longest);
}

/** Whether all of the text is there, and all elements. Long lines are parted into more of `div`. */
function isComplete({ texts, isRefused }: { texts: string[]; isRefused: boolean }) {
	const element = document.querySelector('.note-html')!;
	if (isRefused) return { isSame: element.textContent!.endsWith('\n'.repeat(1_000_000)), others: [] };
	const sources = texts.map((text) => new DOMParser().parseFromString(text, 'text/html').body);
	const count = (roots: Element[]) => {
		const counts: Record<string, number> = {};
		for (const { localName } of roots.flatMap((root) => [...root.querySelectorAll('*')])) counts[localName] = (counts[localName] ?? 0) + 1;
		return counts;
	};
	const [before, after] = [count(sources), count([element])];
	return {
		isSame: element.textContent === sources.map((source) => source.textContent).join(''),
		others: Object.keys(before).filter((name) => name !== 'div' && before[name] !== after[name])
	};
}

test('a page never blocks the window for long, whether it is shown or refused', async ({ page }) => {
	await open(page);
	const busy = new Busy(page);
	test.setTimeout(300_000);
	const long = 'Some words of a text that goes on. ';
	const paragraph = `<p dir="auto">${long.repeat(3)}</p>`;
	const row = `<tr>${'<td>cell</td>'.repeat(5)}</tr>`;
	const item = '<li class="task-list-item"><input type="checkbox" class="task-list-item-checkbox"> a</li>';
	const accepted: Record<string, string[]> = {
		'large table': [`<table><tbody>${row.repeat(5000)}</tbody></table>`],
		'very large table': [`<table><tbody>${row.repeat(16_000)}</tbody></table>`],
		'long log': [`<pre><code>${`2026-01-02 03:04:05 INFO ${long}\n`.repeat(17_500)}</code></pre>`],
		'long paragraph': [`<p dir="auto">${long.repeat(5800)}</p>`],
		'long word': ['x'.repeat(190_000)],
		'long list': [`<ul>${item.repeat(10_000)}</ul>`],
		'one block with many in it': [`<div dir="auto">${paragraph.repeat(20_000)}</div>`],
		'large note in a paragraph': [`<p dir="auto">${ask(1).replace(/<.?section>/g, '')}</p>`, paragraph.repeat(20_000)],
		options: [`<select>${'<option>x</option>'.repeat(18_500)}</select>`],
		'many in one that folds': [`<details open="">${'<b>x</b> '.repeat(5000)}</details>`],
		shapes: [`<svg>${'<path></path>'.repeat(39_000)}</svg>`],
		'long text in Arabic': [`<p dir="auto">${'\u0646\u0635 \u0639\u0631\u0628\u064a '.repeat(2500)}</p>`],
		'long text in Japanese': [`<p>${'\u6f22\u5b57\u3001\u304b\u306a\u3002'.repeat(8000)}</p>`],
		'very long text': ['x'.repeat(16 * 1024 * 1024 - 1000)],
		'a word over elements': [`<p style="word-break: break-word">${`<span>${'x'.repeat(90_000)}</span>`.repeat(5)}</p>`],
		'a word over many elements': [`<table><tbody><tr><td>${'<u>x</u>'.repeat(9000)}</td></tr></tbody></table>`],
		'many in columns': [`<div style="columns: 4"><div style="columns: 4">${`<p>${long.repeat(3)}</p>`.repeat(5000)}</div></div>`],
		'long text in columns': [`<p style="columns: 4 1px">${long.repeat(3000)}</p>`],
		'columns in columns': ['<div style="columns: 4">x'.repeat(300) + '</div>'.repeat(300)],
		'many marks': [`<p>a${'\u0301'.repeat(99_999)}</p>`],
		'letters as codes': [`<p>${'&#1587; '.repeat(190_000)}</p>`],
		'letters that are all looked at': [`<div style="text-transform: capitalize">${`<p>${'some words '.repeat(1000)}</p>`.repeat(800)}</div>`],
		'letters in both directions': [`<p>${'a\u05d0'.repeat(20_000)}</p>`]
	};
	const refused: Record<string, string[]> = {
		'too many options': [`<select>${'<option>x</option>'.repeat(200_000)}</select>`],
		'too many shapes': [`<svg>${'<path></path>'.repeat(400_000)}</svg>`],
		'too large a table': [`<table><tbody>${row.repeat(40_000)}</tbody></table>`],
		'too long a name': [`<img src="/none" alt="${'x '.repeat(4_000_000)}">`],
		'too many that move': ['<marquee>x</marquee>'.repeat(5000)],
		'too many small letters': ['<ruby>x<rt>y</rt></ruby>'.repeat(10_000)]
	};
	const frame = '<div class="markdown-embed-content"><div class="markdown-preview-view"></div></div>';
	/** What a browser lays out in one go, up to `LIMITS.block`. */
	const whole = new Set(['large table', 'very large table', 'options', 'shapes', 'a word over many elements']);
	for (const [name, texts] of Object.entries({ ...accepted, ...refused })) {
		await page.evaluate(() => document.querySelector('.note-html')!.replaceChildren());
		await busy.start();
		const { isRefused } = await page.evaluate(
			async ({ texts, frame }) => {
				const { showPage } = (window as unknown as Shown).notePage;
				const element = document.querySelector('.note-html')!;
				const wait = (time: number) => new Promise((done) => setTimeout(done, time));
				const parts = texts.map((html, at) => ({ file: `${at}.md`, frame: at ? frame : '', html }));
				// Its text is as bad as it can be: only line breaks.
				const source = '\n'.repeat(1_000_000);
				// Without the time in which the texts came here.
				await wait(0);
				(window as unknown as { busy: { start: () => void } }).busy.start();
				await showPage(element, { parts, key: 'key', hash: 'h', tasks: [] }, { vault: 'v', source });
				// The browser has to lay it out and to draw it.
				await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
				await wait(100);
				return { isRefused: !!element.querySelector(':scope > p > strong') };
			},
			{ texts, frame }
		);
		expect(isRefused, name).toBe(name in refused);
		// The largest table that is not refused is laid out at once, for up to 2.3 seconds, so it says little about pauses.
		const longest = name === 'very large table' ? 10_000 : LONGEST_GAP;
		expectShort(await busy.end(name), name, whole.has(name) ? 250_000 : PARTED, longest);
		expect(await page.evaluate(isComplete, { texts, isRefused }), name).toEqual({ isSame: true, others: [] });
	}
});

test('columns never block the window for long, also when it gets another width', async ({ page }) => {
	await open(page);
	const busy = new Busy(page);
	test.setTimeout(300_000);
	// The letters are kept apart by a rule of the page.
	await page.evaluate(async () => {
		await import(/* @vite-ignore */ '/app/src/lib/note.css' as string);
		document.querySelector('.note-html')!.classList.add('note-page');
	});
	const inColumns = (inner: string) => `<div style="columns: 4"><div style="columns: 4">${inner}</div></div>`;
	const inTables = (count: number, inner: string) => '<table><tbody><tr><td>'.repeat(count) + inner + '</td></tr></tbody></table>'.repeat(count);
	const long = 'Some words of a text that goes on. ';
	/** The text, and how many levels of columns are left. */
	const cases: Record<string, [string, number]> = {
		'an article': [inColumns(`<h2>A title</h2><p>${long.repeat(15)}</p>`.repeat(180)), 2],
		'letters that are moved nearer': [inColumns(`<p>${'W '.repeat(3000)}</p>`), 2],
		'such letters, and a style that insists': [inColumns(`<p style="font: 16px serif !important">${'W '.repeat(3000)}</p>`), 2],
		'letters that a style makes such ones': [inColumns(`<p style="text-transform: uppercase">${'a '.repeat(3000)}</p>`), 2],
		'small capitals': [inColumns(`<p style="font-variant: small-caps">${'a '.repeat(10_000)}</p>`), 2],
		'a long word with hyphens': [inColumns(`<p style="hyphens: auto">${'a'.repeat(20_000)}</p>`), 2],
		'a direction for each letter': [inColumns(`<p style="direction: rtl; unicode-bidi: bidi-override">${'a '.repeat(10_000)}</p>`), 0],
		'a direction for fewer letters': [inColumns(`<p style="font-variant: small-caps"><bdo dir="rtl">${'a '.repeat(3000)}</bdo></p>`), 2],
		'a style that is as it would be without it': [inColumns(`<p style="font-variant: small-caps"><i style="unicode-bidi: normal">${'a '.repeat(10_000)}</i></p>`), 2],
		'the same with a direction': [inColumns(`<p style="font-variant: small-caps"><i style="unicode-bidi:normal;direction:rtl">${'a '.repeat(10_000)}</i></p>`), 0],
		'many such letters': [inColumns(`<p>${'T '.repeat(47_000)}</p>`), 2],
		'such letters in narrow lines': [`<p style="max-width: 65px">${'W '.repeat(47_000)}</p>`, 0],
		'large letters': [inColumns(`<p style="font-size: 1000px">${'W '.repeat(4000)}</p>`), 2],
		'larger letters': [inColumns(`<div style="font-size: 1000px"><p style="font-size: 50em">${'x '.repeat(3000)}</p></div>`), 0],
		'higher than browsers can count': [inColumns(`<p style="font-size: 1000px">${'x '.repeat(30_000)}</p>`), 0],
		'a paragraph in Arabic': [inColumns(`<p>${'\u0628\u0639\u0636 \u0648 '.repeat(5000)}</p>`), 2],
		'letters in lines of their own': [inColumns(`<p style="word-break: break-all; max-width: 1px">${'x'.repeat(94_000)}</p>`), 2],
		'a table': [inColumns(`<table><tbody>${'<tr><td>one</td><td>two</td><td>three</td></tr>'.repeat(2100)}</tbody></table>`), 0],
		'tables in one another': [inColumns(inTables(16, 'a').repeat(10)), 1],
		'tables between the columns': [
			inTables(1, `<div style="columns: 4">${inTables(4, `<div style="columns: 4">${inTables(4, `<p>${long}</p>`.repeat(2000))}</div>`)}</div>`),
			1
		]
	};
	for (const [name, [html, levels]] of Object.entries(cases)) {
		await page.evaluate(() => document.querySelector('.note-html')!.replaceChildren());
		await busy.start();
		const left = await page.evaluate(async (html) => {
			const { showPage } = (window as unknown as Shown).notePage;
			const element = document.querySelector<HTMLElement>('.note-html')!;
			const drawn = async () => {
				await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
				await new Promise((done) => setTimeout(done, 50));
			};
			await showPage(element, { parts: [{ file: 'a.md', frame: '', html }], key: 'key', hash: 'h', tasks: [] }, { vault: 'v', source: '' });
			await drawn();
			for (const width of ['640px', '333px', '']) {
				element.style.width = width;
				await drawn();
			}
			const inColumns = [...element.querySelectorAll('[style*="columns: 4"]')];
			return inColumns.some((it) => it.querySelector('[style*="columns: 4"]')) ? 2 : Math.min(inColumns.length, 1);
		}, html);
		expect(left, name).toBe(levels);
		expect((await busy.end(name)).gap, name).toBeLessThan(LONGEST_GAP);
		expect(await page.evaluate(isComplete, { texts: [html], isRefused: false }), name).toEqual({ isSame: true, others: [] });
	}
});

test('ordinary text is shown whole, however long a paragraph is', async ({ page }) => {
	await open(page);
	const busy = new Busy(page);
	test.setTimeout(300_000);
	const words: Record<string, string> = {
		English: 'Some words of a text that goes on. ',
		Greek: '\u039c\u03b5\u03c1\u03b9\u03ba\u03ad\u03c2 \u03bb\u03ad\u03be\u03b5\u03b9\u03c2 ',
		Russian: '\u041d\u0435\u0441\u043a\u043e\u043b\u044c\u043a\u043e \u0441\u043b\u043e\u0432 ',
		Arabic: '\u0628\u0639\u0636 \u0627\u0644\u0643\u0644\u0645\u0627\u062a \u0647\u0646\u0627 ',
		Hebrew: '\u05db\u05de\u05d4 \u05de\u05d9\u05dc\u05d9\u05dd \u05db\u05d0\u05df ',
		Hindi: '\u0915\u0941\u091b \u0936\u092c\u094d\u0926 \u092f\u0939\u093e\u0901 ',
		Tamil: '\u0b9a\u0bbf\u0bb2 \u0b9a\u0bca\u0bb1\u0bcd\u0b95\u0bb3\u0bcd ',
		Thai: '\u0e02\u0e49\u0e2d\u0e04\u0e27\u0e32\u0e21\u0e22\u0e32\u0e27 ',
		Japanese: '\u6f22\u5b57\u3001\u304b\u306a\u3002',
		Korean: '\uba87 \ub9c8\ub514 \ub9d0 ',
		'skin tones': '\u{1f44b}\u{1f3fd} \u{1f469}\u{1f3ff}\u200d\u{1f4bb} ',
		flags: '\u{1f1eb}\u{1f1f7}\u{1f1ef}\u{1f1f5} '
	};
	for (const [name, some] of Object.entries(words)) {
		await busy.start();
		const isWhole = await page.evaluate(
			async ({ some, length }) => {
				const element = document.querySelector('.note-html')!;
				const text = some.repeat(Math.ceil(length / some.length));
				const page = { parts: [{ file: 'a.md', frame: '', html: `<p dir="auto">${text}</p>` }], key: 'key', hash: 'h', tasks: [] };
				await (window as unknown as Shown).notePage.showPage(element, page, { vault: 'v', source: 'x' });
				await new Promise((done) => requestAnimationFrame(() => setTimeout(done, 50)));
				return element.querySelector('p')!.textContent === text;
			},
			{ some, length: name === 'English' ? 1024 * 1024 : 250_000 }
		);
		expect(isWhole, name).toBe(true);
		expectShort(await busy.end(name), name);
	}
});

test('a note that is shown as text is copied as it is', async ({ page }) => {
	await open(page);
	// The last line is so long that it is shown in stretches.
	const source = 'a line\n\n  another\n'.repeat(30_000) + '\n\nend ' + 'words '.repeat(200_000);
	const longest = await page.evaluate(async () => {
		const element = document.querySelector('.note-html')!;
		const start = performance.now();
		// One line, and WebKit would take a minute for it.
		const source = `a${'\u0301'.repeat(99_999)}`;
		await (window as unknown as Shown).notePage.showPage(element, { refused: 'x' }, { vault: 'v', source });
		element.getBoundingClientRect();
		return performance.now() - start;
	});
	expect(longest).toBeLessThan(15_000);
	expect(await page.locator('.note-html pre').evaluate((pre) => pre.textContent!.length)).toBe(100_000);
	const copied = await page.evaluate(async (source) => {
		const element = document.querySelector('.note-html')!;
		await (window as unknown as Shown).notePage.showPage(element, { refused: 'x' }, { vault: 'v', source });
		const pre = element.querySelector('pre')!;
		getSelection()!.selectAllChildren(pre);
		const clipboardData = new DataTransfer();
		const event = new ClipboardEvent('copy', { clipboardData, bubbles: true, cancelable: true });
		pre.firstChild!.dispatchEvent(event);
		const text = clipboardData.getData('text/plain');
		return { pieces: pre.childElementCount, text, isDone: event.defaultPrevented };
	}, source);
	expect(copied.isDone).toBe(true);
	expect(copied.pieces).toBeGreaterThan(1);
	expect(copied.text === source).toBe(true);
});
