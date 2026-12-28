// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { partLongLines, stretches } from './long-lines';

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
		expect(element.querySelector('p')!.lastElementChild!.textContent).toBe('next');
		expect((await part(long)).children.length).toBeGreaterThan(5);
		const many = await part(`<ul><li>${`<i>${ARABIC}</i>`.repeat(20_000)}<ul><li>x</li></ul></li></ul>`);
		expect(many.querySelectorAll('i')).toHaveLength(20_000);
		expect(many.querySelectorAll('li > div > i')).toHaveLength(20_000);
		expect(many.querySelector('li')!.lastElementChild!.localName).toBe('ul');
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
