// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { findText } from './note-find';

/** The text that is found, with a letter of what is around it, and in how many texts it is. */
function find(html: string, before: number, text = 'rocket', slack?: number) {
	const page = document.createElement('div');
	page.innerHTML = html;
	const range = findText(page, page.querySelector('#at')!, text, before, (element) => element.id === 'other', slack);
	if (!range) return null;
	expect(range.toString()).toBe(text);
	const start = document.createRange();
	start.setStart(page, 0);
	start.setEnd(range.startContainer, range.startOffset);
	return start.toString().length;
}

describe('findText', () => {
	it('counts from the place on', () => {
		expect(find('<p>rocket</p><p id="at">a rocket, a rocket</p>', 2)).toBe(8);
		expect(find('<p>rocket</p><p id="at">a rocket, a rocket</p>', 12)).toBe(18);
		expect(find('<p>rocket</p><span id="at"></span><p>a rocket</p>', 2)).toBe(8);
	});

	it('finds the nearest if the count is only about right', () => {
		expect(find('<p id="at">rocket rocket rocket</p>', 9)).toBe(7);
		expect(find('<p id="at">rocket</p>', 200)).toBe(0);
		expect(find('<p id="at">rocket</p>', 201)).toBeNull();
		const far = `<p id="at">a</p><p>${'b'.repeat(300)} rocket, rocket</p>`;
		expect(find(far, 1)).toBeNull();
		expect(find(far, 0, 'rocket', Infinity)).toBe(302);
	});

	it('finds a text over several elements', () => {
		expect(find('<pre id="at"><i>let</i> <b>ro</b><i>cke</i>t()</pre>', 4)).toBe(4);
	});

	it('leaves out what is of another note', () => {
		expect(find('<p id="at"><b id="other">rocket rocket</b>a rocket</p>', 2)).toBe(15);
		expect(find('<p id="at"><b id="other">rocket</b></p>', 0)).toBeNull();
	});

	it('finds nothing where nothing is', () => {
		expect(find('<p id="at"></p>', 0)).toBeNull();
		expect(find('<p id="at">a</p>', 0, '')).toBeNull();
	});
});
