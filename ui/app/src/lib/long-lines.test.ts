// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { LineCost } from './layout-cost';
import { partLongLines, stretches, type Line } from './long-lines';

const part = async (html: string) => {
	const element = document.createElement('div');
	element.innerHTML = html;
	const { textContent } = element;
	await partLongLines(element, async () => {});
	// All of the text is there, in its order.
	expect(element.textContent === textContent).toBe(true);
	return element;
};
const ARABIC = '\u0628\u0639\u0636 \u0627\u0644\u0643\u0644\u0645\u0627\u062a ';

describe('long lines', () => {
	it('are parted where a browser would stop for long, and only there', async () => {
		const [long, usual] = [ARABIC.repeat(20_000), 'Some words. '.repeat(90_000)];
		const element = await part(`<p>${long}</p><p>${usual}</p>`);
		const [first, second] = element.children;
		expect(first.children.length).toBeGreaterThan(5);
		expect([...first.children].every((it) => it.localName === 'div' && it.textContent!.endsWith(' '))).toBe(true);
		expect(second.children).toHaveLength(0);
	});

	it('are parted in the elements that they are in, and at the end of all', async () => {
		const long = ARABIC.repeat(20_000);
		const element = await part(`<p>a <b class="x">${long}</b> z<br>next</p>`);
		expect(element.querySelectorAll('p > b')).toHaveLength(1);
		expect(element.querySelectorAll('b > div').length).toBeGreaterThan(5);
		expect(element.querySelector('p')!.lastElementChild!.innerHTML).toBe(' z<br>next');
		expect((await part(long)).children.length).toBeGreaterThan(5);
		const many = await part(`<ul><li>${`<i>${ARABIC}</i>`.repeat(20_000)}<ul><li>x</li></ul></li></ul>`);
		expect(many.querySelectorAll('i')).toHaveLength(20_000);
		expect(many.querySelectorAll('li > div > i')).toHaveLength(20_000);
		expect(many.querySelector('li')!.lastElementChild!.localName).toBe('ul');
	});

	it('keep each line as one line if they are parted at `<br>`', async () => {
		const text = Array.from({ length: 5000 }, (_, at) => `line ${at}`).join('<br>');
		const element = await part(`<p>${text}</p>`);
		const blocks = [...element.firstElementChild!.children];
		expect(blocks.length).toBeGreaterThan(2);
		expect(blocks.every((it) => it.localName === 'div')).toBe(true);
		expect(blocks.map((it) => it.innerHTML).join('') === text).toBe(true);
		// A break at the end of a block is no line of its own, but one at its start is.
		for (const block of blocks.slice(0, -1)) expect(block.lastChild!.nodeName).toBe('BR');
		for (const block of blocks) expect(block.firstChild!.nodeName).toBe('#text');
		const after = await part(`<p>${ARABIC.repeat(20_000)}<br>next</p>`);
		expect(after.querySelector('p')!.lastElementChild!.innerHTML).toBe('next');
	});

	it('are parted earlier in columns, where the browser lays them out again and again', async () => {
		const [usual, arabic] = ['Some words. '.repeat(2000), ARABIC.repeat(1000)];
		const count = async (styles: string[], text: string) => {
			const element = await part(styles.reduceRight((all, style) => `<div style="${style}">${all}</div>`, `<p>${text}</p>`));
			return element.querySelector('p')!.children.length;
		};
		expect(await count([], arabic)).toBe(0);
		expect(await count(['column-gap: 1px'], arabic)).toBe(0);
		const [one, two] = [await count(['columns: 4'], arabic), await count(['columns: 4', 'column-count: 2'], arabic)];
		expect(one).toBeGreaterThan(1);
		expect(two).toBeGreaterThan(2 * one);
		expect(await count(['columns: 4', 'columns: 4'], usual)).toBe(0);
		const after = await part(`<div style="columns: 4"><p style="columns: 4">a</p></div><p>${arabic}</p>`);
		expect(after.lastElementChild!.children).toHaveLength(0);
	});

	it('leave a field and a dropdown in one piece', async () => {
		const long = ARABIC.repeat(5000);
		const [options, shapes] = [`<option>${long.repeat(4)}</option>`.repeat(2), '<path></path>'.repeat(21_000)];
		const element = await part(`<p>${long.repeat(4)}<textarea>${long.repeat(4)}</textarea><select>${options}</select><svg>${shapes}</svg>${long.repeat(4)}</p>`);
		expect(element.querySelectorAll('p > div').length).toBeGreaterThan(2);
		expect(element.querySelectorAll('textarea div, select div, svg div')).toHaveLength(0);
		expect(element.querySelector('textarea')!.value === long.repeat(4)).toBe(true);
	});

	it('cost more for each letter, the longer they are, in an alphabet other than Latin', () => {
		const work = (text: string, count: number) => new LineCost().add(text.repeat(count), 0, text.length * count, Infinity, 'wide').work;
		const [russian, english] = ['\u0441\u043b\u043e\u0432\u043e ', 'words '].map((text) => work(text, 40_000) / work(text, 4000));
		expect(russian).toBeGreaterThan(30);
		expect(english).toBeLessThan(12);
	});

	it('are parted before and after a list in the same element', async () => {
		const long = ARABIC.repeat(20_000);
		const element = await part(`<ul><li>${long}<ul><li>x</li></ul>${long}</li></ul>`);
		const blocks = [...element.querySelector('li')!.children].map((it) => it.localName);
		const at = blocks.indexOf('ul');
		expect(blocks.lastIndexOf('ul')).toBe(at);
		expect(at).toBeGreaterThan(5);
		expect(blocks.length - at).toBeGreaterThan(5);
	});

	it('have no empty line where one starts with a space', async () => {
		for (const count of [999, 1000, 1001, 1999, 2000]) {
			const line = '<b>x</b> '.repeat(count);
			const element = await part(`<p>${[line, line, line, line, line, line].join('<br>')}</p>`);
			const blocks = [...element.firstElementChild!.children];
			expect(blocks.length).toBeGreaterThan(5);
			for (const block of blocks) expect(block.innerHTML, `${count}`).not.toMatch(/^\s*<br>/);
		}
	});

	it('go on in the next piece of a page if they are in no element', async () => {
		const pieces = [ARABIC.repeat(20_000), 'and <i>more</i>', '<br>end', '<p>a</p>\n', 'b'].map((html) => {
			const element = document.createElement('div');
			element.innerHTML = html;
			return element;
		});
		const line: Line = { isOpen: false, last: null };
		for (const piece of pieces) await partLongLines(piece, async () => {}, line);
		expect(pieces[0].childElementCount).toBeGreaterThan(5);
		expect(pieces[1].innerHTML).toBe('<div>and <i>more</i><br></div>');
		// The line ended before it.
		expect(pieces.slice(2).map((it) => it.innerHTML)).toEqual(['<div>end</div>', '<p>a</p>\n', 'b']);
	});

	it('are parted if there is very much in them', async () => {
		const few = await part(`<p>${'<b>x</b> '.repeat(1900)}</p>`);
		expect(few.querySelectorAll('div')).toHaveLength(0);
		const many = await part(`<p>${'<b>x</b> '.repeat(5000)}</p>`);
		expect(many.querySelectorAll('p > div')).toHaveLength(5);
		expect(many.querySelectorAll('p > div > b')).toHaveLength(5000);
	});

	it('are like what is right in a `details` with very much in it', async () => {
		const small = await part(`<details><summary>s</summary>${'<p>x</p>'.repeat(1000)}</details>`);
		expect(small.querySelectorAll('div')).toHaveLength(0);
		for (const [before, after] of [[0, 5000], [5000, 5000]]) {
			const element = await part(`<details>${'<p>x</p>'.repeat(before)}<summary>s</summary>${'<p>x</p>'.repeat(after)}</details>`);
			expect(element.querySelectorAll('details > summary')).toHaveLength(1);
			expect(element.querySelectorAll('details > p')).toHaveLength(0);
			expect(element.querySelectorAll('details > div > p')).toHaveLength(before + after);
			expect(element.firstElementChild!.childElementCount).toBeLessThan(10);
		}
	});

	it('end at a space, a line break, or at least at a whole letter', () => {
		const parts = (text: string, most: number) => {
			const found = [...stretches(text, 0, text.length, most)].map(([from, to]) => text.slice(from, to));
			expect(found.join('')).toBe(text);
			expect(found.length).toBeGreaterThan(2);
			return found.slice(0, -1);
		};
		expect(parts('some words '.repeat(500), 40).every((it) => it.endsWith(' '))).toBe(true);
		expect(parts('some words\nof code '.repeat(500), 40).every((it) => it.endsWith('\n'))).toBe(true);
		const emoji = '\u{1f469}\u{1f3ff}\u200d\u{1f4bb}';
		for (const it of parts('e\u0301'.repeat(3000), 60)) expect(it).toMatch(/^(e\u0301)+$/);
		for (const it of parts(emoji.repeat(3000), 60)) expect(it).not.toMatch(/^[\u200d\u{1f3ff}]|[\ud800-\udbff]$/u);
		// There is no whole letter.
		expect(parts('\u0301'.repeat(3000), 100).length).toBeGreaterThan(1);
	});
});
