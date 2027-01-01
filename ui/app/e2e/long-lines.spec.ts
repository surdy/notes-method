import { expect, test, type Page } from '@playwright/test';

/** Each line of an element: where its text starts and ends. */
type LineAt = { left: number; right: number; top: number };
type Lines = { whole: LineAt[]; parted: LineAt[]; seams: number[]; parts: number };

async function open(page: Page) {
	test.setTimeout(120_000);
	await page.goto('/app/agent-harness');
	await page.evaluate(async () => {
		await import(/* @vite-ignore */ '/app/src/lib/note.css' as string);
		document.body.innerHTML = '<div class="note-html note-page" style="width: 640px; overflow-wrap: break-word; font: 16px/1.5 serif"></div>';
	});
}

/** The lines of a note as it is written, and as it is shown, at the same place. */
const linesOf = (page: Page, html: string): Promise<Lines> =>
	page.evaluate(async (html) => {
		const { appendParted, partLongLines } = await import(/* @vite-ignore */ '/app/src/lib/long-lines.ts' as string);
		const note = document.querySelector('.note-html')!;
		const lines = () => {
			const found: LineAt[] = [];
			const starts: number[] = [];
			const texts = document.createTreeWalker(note, NodeFilter.SHOW_TEXT);
			for (let text = texts.nextNode(); text; text = texts.nextNode()) {
				const range = document.createRange();
				range.selectNodeContents(text);
				const rects = [...range.getClientRects()].filter((it) => it.width > 1);
				if (rects.length > 0 && /^div$/i.test(text.parentElement!.localName) && !text.previousSibling) starts.push(found.length);
				for (const { left, right, top } of rects) {
					const last = found.at(-1);
					if (last && Math.abs(last.top - top) < 2 && Math.abs(last.right - left) < 2) last.right = right;
					else found.push({ left, right, top });
				}
			}
			return { found, starts };
		};
		note.innerHTML = html;
		// Browsers part a text of more than 64 Ki letters, in the middle of a line.
		note.normalize();
		const whole = lines().found;
		note.innerHTML = '';
		const nodes = document.createRange().createContextualFragment(html);
		nodes.normalize();
		await partLongLines(nodes, async () => {});
		appendParted(note, nodes);
		const { found: parted, starts: seams } = lines();
		return { whole, parted, seams, parts: note.querySelectorAll('.line-rest').length };
	}, html);

const WORDS = 'Some ordinary words of a paragraph. ';
const CAPS = 'font-variant: small-caps';
const long = WORDS.repeat(1100);
const broken = `${WORDS.repeat(5)}<br>`.repeat(220);

const HEBREW = '\u05db\u05de\u05d4 \u05de\u05d9\u05dc\u05d9\u05dd \u05db\u05d0\u05df ';
const [english, hebrew] = [WORDS.repeat(1100), HEBREW.repeat(2500)];

/** Each has small capitals, which are parted in no columns too. */
const CASES: Record<string, string> = {
	plain: `<p style="${CAPS}">${long}</p>`,
	indented: `<p style="${CAPS}; text-indent: 2em">${long}</p>`,
	'indented, and it insists': `<p style="${CAPS}; text-indent: 2em !important">${long}</p>`,
	'indented from around it': `<blockquote style="${CAPS}; text-indent: 10%"><p>${long}</p></blockquote>`,
	hanging: `<p style="${CAPS}; text-indent: 2em hanging">${long}</p>`,
	'each line': `<p style="${CAPS}; text-indent: 2em each-line">${broken}</p>`,
	'each line, and a seam in one': `<p style="${CAPS}; text-indent: 2em each-line">${long}<b>and</b> more<br>${broken}</p>`,
	'hanging at each line': `<p style="${CAPS}; text-indent: 2em hanging each-line">${broken}</p>`,
	'indented, with breaks': `<p style="${CAPS}; text-indent: 2em">${broken}</p>`,
	'space and lines around it': `<p style="${CAPS}; text-indent: 2em; padding: 20px; margin: 30px; border: 3px solid red; background: yellow">${long}</p>`,
	justified: `<p style="${CAPS}; text-align: justify; text-indent: 1em">${long}</p>`,
	'last line at the right': `<p style="${CAPS}; text-align-last: right">${long}</p>`,
	'from right to left': `<p dir="rtl" style="${CAPS}; text-indent: 2em">${long}</p>`,
	'in Hebrew': `<p dir="rtl" style="${CAPS}; text-indent: 2em">${hebrew}</p>`,
	'in an item': `<ul><li style="${CAPS}; text-indent: 1em">${long}</li></ul>`,
	'in an item with its bullet inside': `<ul style="list-style-position: inside"><li style="${CAPS}">${long}</li></ul>`,
	'in an item with its bullet inside, indented': `<ul style="list-style-position: inside"><li style="${CAPS}; text-indent: 1em">${long}</li></ul>`,
	'in an item with a list': `<ul><li style="${CAPS}; text-indent: 1em">${long}<ul><li>x</li></ul></li></ul>`,
	'after a block': `<ul><li style="${CAPS}; text-indent: 1em"><p>A block.</p>${long}<ul><li>x</li></ul>${long}</li></ul>`,
	'after a short text': `<p style="${CAPS}; text-indent: 2em"><b>Note:</b> ${long}</p>`,
	'in an element': `<p style="text-indent: 2em"><i style="${CAPS}">${long}</i></p>`,
	'with its spaces': `<p style="${CAPS}; text-indent: 2em; white-space: pre-wrap">${`${WORDS.repeat(9)}\n\n`.repeat(120)}</p>`,
	'in columns': `<div style="columns: 3"><div style="columns: 2"><p style="direction: ltr; text-indent: 1em; white-space: pre-wrap">${WORDS.repeat(160)}</p></div></div>`
};

for (const [name, html] of Object.entries(CASES)) {
	test(`the lines of a parted paragraph are where those of a whole one are: ${name}`, async ({ page, browserName }) => {
		await open(page);
		const { whole, parted, seams, parts } = await linesOf(page, html);
		expect(parts).toBeGreaterThan(1);
		expect(whole.length).toBeGreaterThan(50);
		// A part can end before the line is full, so there can be one line more for each.
		expect(parted.length).toBeGreaterThanOrEqual(whole.length);
		expect(parted.length).toBeLessThanOrEqual(whole.length + parts);
		const near = (one: number, other: number) => Math.abs(one - other) < 1.5;
		const sameStart = (one: LineAt, other: LineAt) => near(one.left, other.left) && near(one.right, other.right) && near(one.top, other.top);
		expect(sameStart(parted[0], whole[0]), JSON.stringify([parted[0], whole[0]])).toBe(true);
		if (name === 'in columns') {
			// Where the columns end is another matter, but no line starts where none did.
			const starts = new Set(whole.slice(1).map(({ left }) => Math.round(left)));
			for (const { left } of parted.slice(1)) expect([...starts].some((it) => near(it, left)), `${left}`).toBe(true);
			return;
		}
		// All of them are as far from the edge as the lines of the whole one, and as far below one another.
		const isRight = /rtl/.test(html);
		const edge = ({ left, right }: LineAt) => (isRight ? right : left);
		const last = parted.length - 1;
		if (!/each-line|<br>/.test(html)) {
			const edges = whole.slice(1, -1).map((it) => Math.round(edge(it)));
			for (const at of seams.filter((it) => it > 0 && it < last)) {
				expect(edges.some((it) => near(it, edge(parted[at]))), `line ${at}, ${edge(parted[at])}`).toBe(true);
				expect(edges.some((it) => near(it, edge(parted[at - 1]))), `line ${at - 1}, ${edge(parted[at - 1])}`).toBe(true);
			}
		} else {
			// The seams are at breaks there or not, and the same lines are indented.
			const indented = (all: LineAt[]) => all.map((it) => Math.round(edge(it)));
			const [all, own] = [new Set(indented(whole.slice(1))), indented(parted.slice(1))];
			for (const it of own) expect([...all].some((other) => near(it, other)), `${it}`).toBe(true);
			// As many lines as before start like the first one. Not in Chromium, which does not know `each-line`.
			const likeFirst = (lines: LineAt[]) => lines.filter((it) => near(edge(it), edge(whole[0]))).length;
			if (/each-line/.test(html) && browserName === 'webkit') expect(likeFirst(parted)).toBe(likeFirst(whole));
		}
		// The last line has other words in it, so there only its end is the same.
		const end = /align-last/.test(html) ? ({ right }: LineAt) => right : edge;
		expect(near(end(parted[last]), end(whole.at(-1)!)), JSON.stringify([parted[last], whole.at(-1)])).toBe(true);
		const steps = (all: LineAt[]) => new Set(all.slice(1).map(({ top }, at) => Math.round(top - all[at].top)));
		for (const step of steps(parted)) expect([...steps(whole)].some((it) => near(it, step)), `${step}`).toBe(true);
	});
}

test('a paragraph is whole where a browser has it in no time', async ({ page }) => {
	await open(page);
	const { whole, parted, parts } = await linesOf(page, `<p style="direction: ltr; text-indent: 2em">${WORDS.repeat(858)}</p>`);
	expect(parts).toBe(0);
	expect(parted).toEqual(whole);
});

/** Something says in which order the letters are, so that a part could have another order than the whole. */
const TURNED: Record<string, string> = {
	'an English start': `<p style="${CAPS}; unicode-bidi: plaintext">An English start. ${hebrew}</p>`,
	'a Hebrew start': `<p style="${CAPS}; unicode-bidi: plaintext; text-indent: 2em">${HEBREW}${english}</p>`,
	'digits first, and a break': `<p style="${CAPS}; unicode-bidi: plaintext">12 (34) ${hebrew}<br>12 ${english}</p>`,
	'an element with its own direction': `<p style="${CAPS}; unicode-bidi: plaintext"><bdi dir="rtl">abc</bdi> ${hebrew}</p>`,
	'only such an element': `<p style="${CAPS}">${english}<b dir="rtl">abc ${hebrew}</b></p>`,
	'a style that is inherited': `<p style="${CAPS}; direction: rtl; unicode-bidi: bidi-override"><i style="unicode-bidi: inherit">${english}</i></p>`,
	'line breaks that stay': `<p style="${CAPS}; unicode-bidi: plaintext; white-space-collapse: preserve">An English start. ${HEBREW.repeat(600)}\n${hebrew}</p>`,
	'letters from right to left': `<p style="${CAPS}; text-indent: 2em; direction: rtl; unicode-bidi: bidi-override">${english}</p>`,
	'bdo': `<p style="${CAPS}"><bdo dir="rtl">${english}</bdo></p>`,
	'a style around it': `<blockquote style="${CAPS}; unicode-bidi: bidi-override"><ul><li>${english}</li></ul></blockquote>`
};

for (const [name, html] of Object.entries(TURNED)) {
	test(`a paragraph whose letters have an order of their own is whole: ${name}`, async ({ page }) => {
		await open(page);
		const { whole, parted, parts } = await linesOf(page, html);
		expect(parts).toBe(0);
		expect(await page.locator('.note-html div').count()).toBe(0);
		expect(whole.length).toBeGreaterThan(50);
		expect(parted).toEqual(whole);
	});
}

const LINE = `${HEBREW.repeat(5)}\n`;
/** Each line of code has the direction of its first letter, if the code has none. */
const CODE: Record<string, string> = {
	'an English start': `<pre dir="auto"><code>An English heading.\n${LINE.repeat(1500)}</code></pre>`,
	'a Hebrew start': `<pre dir="auto"><code>${LINE}${`An English line.\n${LINE}`.repeat(1400)}</code></pre>`,
	'elements in it': `<pre dir="auto"><code><span>An English heading.\n</span>${`<span>${LINE.repeat(40)}</span>`.repeat(40)}</code></pre>`,
	'an element around all of it': `<pre dir="auto"><code><b><i>An English heading.\n${LINE.repeat(1500)}</i></b></code></pre>`,
	'no such element': `<pre dir="auto">An English heading.\n${LINE.repeat(1500)}</pre>`,
	'one direction': `<pre dir="ltr"><code>An English heading.\n${LINE.repeat(1500)}</code></pre>`
};

for (const [name, html] of Object.entries(CODE)) {
	test(`each line of code is at the side where it would be in one piece: ${name}`, async ({ page }) => {
		await open(page);
		const { whole, parted, parts } = await linesOf(page, html);
		expect(parts).toBeGreaterThan(1);
		expect(parted.length).toBe(whole.length);
		const sides = new Set(whole.map(({ left }) => Math.round(left)));
		expect(sides.size > 1).toBe(name !== 'one direction');
		const isAway = (it: LineAt, at: number) => Math.abs(it.left - whole[at].left) > 1.5 || Math.abs(it.right - whole[at].right) > 1.5;
		expect(parted.findIndex(isAway)).toBe(-1);
	});
}

/** All that says something about directions, on a `pre` and on one around it. */
const AROUND: Record<string, [string, string] | null> = {
	'nothing': null,
	'auto': ['<pre dir="auto">Title\n', `${LINE}</pre>`],
	'rtl': ['<pre dir="rtl">Title\n', `${LINE}</pre>`],
	'ltr': ['<pre dir="ltr">Title\n', `${LINE}</pre>`],
	'a style': ['<pre dir="auto" style="unicode-bidi: bidi-override; direction: rtl">Title\n', `${LINE}</pre>`],
	'a block': ['<pre dir="auto">Title\n<div>', `</div>${LINE}</pre>`],
	'a block that inherits it': ['<pre dir="auto">Title\n<div style="unicode-bidi: inherit">', `</div>${LINE}</pre>`]
};
const DIRS = ['', 'dir="auto"', 'dir="ltr"', 'dir="rtl"'];
const ORDERS = ['', 'normal', 'normal !important', 'embed', 'isolate', 'bidi-override', 'isolate-override', 'plaintext', 'inherit', 'initial', 'unset', 'revert', 'revert-layer'];

for (const [name, around] of Object.entries(AROUND)) {
	test(`each line of code has the direction that browsers give it, with this around it: ${name}`, async ({ page }) => {
		await open(page);
		test.setTimeout(400_000);
		const code = `An English heading.\n${LINE.repeat(3)}12 (34)\n${`Some English.\n${LINE.repeat(5)}`.repeat(300)}`;
		const wrong: string[] = [];
		for (const dir of DIRS) {
			for (const order of around ? ORDERS.filter((it) => /^(?:|normal|bidi-override|plaintext|inherit|revert-layer)$/.test(it)) : ORDERS) {
				for (const direction of ['', 'rtl']) {
					const style = `${order && `unicode-bidi: ${order};`}${direction && `direction: ${direction}`}`;
					const pre = `<pre ${dir}${style && ` style="${style}"`}><code>${code}</code></pre>`;
					const { whole, parted, parts } = await linesOf(page, around ? around.join(pre) : pre);
					const isAway = (it: LineAt, at: number) => Math.abs(it.left - whole[at]?.left) > 1.5 || Math.abs(it.right - whole[at]?.right) > 1.5;
					const at = parted.findIndex(isAway);
					if (parts === 0 || parted.length !== whole.length || at >= 0) wrong.push(`${dir} ${style}: ${parts} parts, ${parted.length}/${whole.length} lines, ${at}`);
				}
			}
		}
		expect(wrong).toEqual([]);
	});
}

/** They say something about directions themselves, but in which one a line of code goes is up to the `pre`. */
const WITHIN = ['code style="unicode-bidi: isolate"', 'code style="unicode-bidi: plaintext"', 'code style="unicode-bidi: normal"', 'code style="unicode-bidi: embed; direction: rtl"', 'code style="unicode-bidi: bidi-override; direction: rtl"', 'bdi', 'bdo dir="rtl"', 'b dir="rtl"', 'b dir="ltr"'];

test('elements in code do not change the direction of its lines', async ({ page }) => {
	await open(page);
	const code = `An English heading.\n${LINE.repeat(3)}12 (34)\n${`Some English.\n${LINE.repeat(5)}`.repeat(300)}`;
	const wrong: string[] = [];
	for (const within of WITHIN) {
		const { whole, parted, parts } = await linesOf(page, `<pre dir="auto">Title\n<${within}>${code}</${within.split(' ')[0]}></pre>`);
		const isAway = (it: LineAt, at: number) => Math.abs(it.left - whole[at]?.left) > 1.5 || Math.abs(it.right - whole[at]?.right) > 1.5;
		const at = parted.findIndex(isAway);
		if (parts === 0 || parted.length !== whole.length || at >= 0) wrong.push(`${within}: ${parts} parts, ${parted.length}/${whole.length} lines, ${at}`);
	}
	expect(wrong).toEqual([]);
});

test('a page gives its code the order that the browser has for the `pre`', async ({ page }) => {
	await open(page);
	const code = `<code>An English heading.\n${LINE.repeat(1500)}</code>`;
	const html = `<pre dir="auto">${code}</pre><pre dir="ltr">${code}</pre><pre dir="auto" style="unicode-bidi: revert-layer">${code}</pre>`;
	const orders = await page.evaluate(async (html) => {
		const { showPage } = await import(/* @vite-ignore */ '/app/src/lib/note-page.ts' as string);
		const element = document.querySelector('.note-html')!;
		await showPage(element, { parts: [{ file: 'a.md', frame: '', html }], key: 'key', hash: 'h', tasks: [] }, { vault: 'v', source: 'the source' });
		return [...element.querySelectorAll('pre')].map((pre) => {
			const blocks = [...pre.querySelectorAll('.line-code')];
			return { isParted: blocks.length > 1, pre: getComputedStyle(pre).unicodeBidi, blocks: [...new Set(blocks.map((it) => getComputedStyle(it).unicodeBidi))] };
		});
	}, html);
	expect(orders.map(({ isParted }) => isParted)).toEqual([true, true, true]);
	expect(orders[0].pre).toBe('plaintext');
	for (const { pre, blocks } of orders) expect(blocks).toEqual([pre]);
});

test('each line before a break is the last one of its text, also in the parts', async ({ page }) => {
	await open(page);
	// The first block has many of them, and ends within a line.
	const html = `${`${WORDS.repeat(3)}<br>`.repeat(40)}<i>and</i> ${long}<br>${broken}`;
	const { whole, parted, parts } = await linesOf(page, `<p style="${CAPS}; text-align-last: right">${html}</p>`);
	expect(parts).toBeGreaterThan(1);
	expect(parts).toBeLessThan(15);
	const edge = Math.max(...whole.map(({ right }) => right));
	const atEdge = (all: LineAt[]) => all.filter(({ right }) => edge - right < 1.5).length;
	expect(atEdge(whole)).toBeGreaterThanOrEqual(220);
	expect(atEdge(parted)).toBeGreaterThanOrEqual(atEdge(whole) - 2 * parts);
});
