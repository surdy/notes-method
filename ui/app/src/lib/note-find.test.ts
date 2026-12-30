// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { findText } from './note-find';

/** The text that is found, with a letter of what is around it, and in how many texts it is. */
function find(html: string, before: number | null, text = 'rocket') {
	const page = document.createElement('div');
	page.innerHTML = html;
	const range = findText(page, page.querySelector('#at')!, text, before, (element) => element.id === 'other');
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

	it('takes the only one if the count is not right, and none of several', () => {
		expect(find('<p>rocket</p><p id="at">a rocket</p>', 50)).toBe(8);
		expect(find('<p id="at">a rocket</p>', null)).toBe(2);
		expect(find(`<p id="at">a</p><p>${'b'.repeat(300)} rocket</p>`, 1)).toBe(302);
		expect(find('<p id="at">rocket rocket rocket</p>', 7)).toBe(7);
		expect(find('<p id="at">rocket rocket rocket</p>', 8)).toBeNull();
		expect(find('<p id="at">rocket rocket</p>', null)).toBeNull();
		expect(find('<p id="at">rocket</p><p>rocket</p>', 200)).toBeNull();
		// They can overlap.
		expect(find('<p id="at">red red red</p>', null, 'red red')).toBeNull();
		expect(find('<p id="at">red red red</p>', 5, 'red red')).toBeNull();
		expect(find('<p id="at">red red red</p>', 4, 'red red')).toBe(4);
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
