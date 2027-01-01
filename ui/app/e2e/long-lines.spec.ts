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
		const { partLongLines } = await import(/* @vite-ignore */ '/app/src/lib/long-lines.ts' as string);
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
		const whole = lines().found;
		note.innerHTML = '';
		const nodes = document.createRange().createContextualFragment(html);
		await partLongLines(nodes, async () => {});
		note.append(nodes);
		const { found: parted, starts: seams } = lines();
		return { whole, parted, seams, parts: note.querySelectorAll('.line-rest').length };
	}, html);

const WORDS = 'Some ordinary words of a paragraph. ';
const CAPS = 'font-variant: small-caps';
const long = WORDS.repeat(1100);
const broken = `${WORDS.repeat(5)}<br>`.repeat(220);

const HEBREW = '\u05db\u05de\u05d4 \u05de\u05d9\u05dc\u05d9\u05dd \u05db\u05d0\u05df ';
const own = (inner: string, more = '') => `<p style="${CAPS}; unicode-bidi: plaintext${more}">${inner}</p>`;
const [english, hebrew] = [WORDS.repeat(700), HEBREW.repeat(2500)];

/** Each line has the direction of its first letter, and so have all lines that go on with it. */
const DIRECTIONS: Record<string, string> = {
	'own direction, English first': own(`An English start. ${hebrew} English end.`),
	'own direction, Hebrew first': own(`${HEBREW}${english}${HEBREW}`),
	'own direction, digits first': own(`${'12 (34), '.repeat(5)}${hebrew}${english}`),
	'own direction, with breaks': own(`An English start. ${hebrew}<br>${HEBREW}${english}<br>12 ${hebrew}<br>12 ${english}`),
	'own direction, breaks in the text': own(`An English start. ${hebrew}\n${HEBREW}${english}\n12 ${hebrew}\n12 ${english}`, '; white-space: pre-wrap'),
	'own direction, in elements': own(`An <b>English</b> start. <i>${hebrew}</i> <b>${HEBREW}</b>${hebrew}<br><bdi>abc</bdi> <i>${hebrew}</i>${english}`),
	'own direction, indented': own(`An English start. ${hebrew}`, '; text-indent: 2em'),
	'own direction, Hebrew first, indented': own(`${HEBREW}${english}`, '; text-indent: 2em'),
	'direction by itself, English first': `<p dir="auto" style="${CAPS}">An English start. ${hebrew}<br>${hebrew}</p>`,
	'direction by itself, Hebrew first': `<p dir="auto" style="${CAPS}">${HEBREW}${english}<br>${english}</p>`,
	'direction by itself, around it': `<blockquote dir="auto" style="${CAPS}"><p>12 ${hebrew}<br>${english}</p></blockquote>`,
	'direction by itself, in code': `<pre dir="auto" style="${CAPS}; white-space: pre-wrap">An English start. ${hebrew}\n${hebrew}\n${english}</pre>`
};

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
	'letters from right to left': `<p style="${CAPS}; text-indent: 2em; direction: rtl; unicode-bidi: bidi-override">${long}</p>`,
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

test('letters that a style puts from right to left are so in each part', async ({ page }) => {
	await open(page);
	const { parts } = await linesOf(page, CASES['letters from right to left']);
	expect(parts).toBeGreaterThan(1);
	const areTurned = await page.locator('.line-rest').evaluateAll((all) =>
		all.map((part) => {
			const [first, second] = [0, 1].map((at) => {
				const range = document.createRange();
				range.setStart(part.firstChild!, at);
				range.setEnd(part.firstChild!, at + 1);
				return range.getBoundingClientRect().left;
			});
			return first > second;
		})
	);
	expect(new Set(areTurned)).toEqual(new Set([true]));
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

type Side = 'left' | 'right' | 'full' | 'neither' | 'none';

/** At which side the line of every hundredth letter is, in the note as it is written and as it is shown. */
const sidesOf = (page: Page, html: string): Promise<{ whole: Side[]; parted: Side[]; parts: number }> =>
	page.evaluate(async (html) => {
		const { partLongLines } = await import(/* @vite-ignore */ '/app/src/lib/long-lines.ts' as string);
		const note = document.querySelector('.note-html')!;
		const sides = () => {
			const element = note.querySelector('p, pre')!;
			const [outer, style] = [element.getBoundingClientRect(), getComputedStyle(element)];
			const box = { left: outer.left + parseFloat(style.paddingLeft) + parseFloat(style.borderLeftWidth), right: outer.right - parseFloat(style.paddingRight) - parseFloat(style.borderRightWidth) };
			const rows = new Map<number, { left: number; right: number }>();
			const places: number[] = [];
			const range = document.createRange();
			const texts = document.createTreeWalker(note, NodeFilter.SHOW_TEXT);
			let count = 0;
			for (let text = texts.nextNode() as Text | null; text; text = texts.nextNode() as Text | null) {
				range.selectNodeContents(text);
				for (const { left, right, bottom, width } of range.getClientRects()) {
					if (width < 1) continue;
					const row = rows.get(Math.round(bottom)) ?? { left, right };
					rows.set(Math.round(bottom), { left: Math.min(left, row.left), right: Math.max(right, row.right) });
				}
				for (let at = (100 - (count % 100)) % 100; at < text.length; at += 100) {
					range.setStart(text, at);
					range.setEnd(text, at + 1);
					const rect = [...range.getClientRects()].at(-1);
					places.push(rect && rect.width > 0 ? Math.round(rect.bottom) : NaN);
				}
				count += text.length;
			}
			return places.map((place) => {
				const row = [place, place - 1, place + 1].map((it) => rows.get(it)).find((it) => it);
				if (!row) return 'none';
				const [before, after] = [row.left - box.left > 2, box.right - row.right > 2];
				return before && after ? 'neither' : before ? 'right' : after ? 'left' : 'full';
			});
		};
		note.innerHTML = html;
		const whole = sides();
		note.innerHTML = '';
		const nodes = document.createRange().createContextualFragment(html);
		await partLongLines(nodes, async () => {});
		note.append(nodes);
		return { whole, parted: sides(), parts: note.querySelectorAll('.line-rest').length };
	}, html) as Promise<{ whole: Side[]; parted: Side[]; parts: number }>;

for (const [name, html] of Object.entries(DIRECTIONS)) {
	test(`the parts of a paragraph have its direction: ${name}`, async ({ page }) => {
		await open(page);
		const { whole, parted, parts } = await sidesOf(page, html);
		expect(parts).toBeGreaterThan(1);
		expect(parted).toHaveLength(whole.length);
		const isSide = (side: Side) => side === 'left' || side === 'right';
		const both = whole.map((side, at) => [side, parted[at], `${at}`]).filter(([one, other]) => isSide(one as Side) && isSide(other as Side));
		expect(both.length).toBeGreaterThan(100);
		const others = both.filter(([one, other]) => one !== other);
		expect(others.length, `${others.length} of ${both.length}: ${others.slice(0, 3).join(' ')} … ${others.at(-1)}`).toBe(0);
		// Only the first line is indented.
		const neither = (sides: Side[]) => sides.filter((side) => side === 'neither').length;
		expect(neither(parted)).toBeLessThanOrEqual(neither(whole) + 1);
	});
}

test('the parts of a paragraph in columns have its direction', async ({ page }) => {
	await open(page);
	const html = `<div style="columns: 3"><div style="columns: 2"><p style="unicode-bidi: plaintext">An English start. ${HEBREW.repeat(250)}</p></div></div>`;
	expect((await linesOf(page, html)).parts).toBeGreaterThan(1);
	const classes = await page.locator('.line-rest').evaluateAll((all) => all.map((it) => it.className));
	expect(new Set(classes)).toEqual(new Set(['line-rest line-own line-ltr']));
});
