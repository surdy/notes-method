import { describe, expect, it } from 'vitest';

import { isSavedAs, lineBefore, linesAsHere, noteSource } from './note-source.ts';

const DATES = 'created: 2026-01-01 10:00\nupdated: 2026-01-01 10:00';

describe('isSavedAs', () => {
	it.each([
		['plain', undefined, 'plain\n'],
		['', undefined, '\n'],
		['---\na: 1\n---\nbody\n', `a: 1\n${DATES}`, 'body\n'],
		['---\na: 1\n---\n\nbody', `a: 1\n${DATES}`, '\nbody\n'],
		['---\n---\nbody', DATES, 'body\n'],
		['---\na: 1\n---', `a: 1\n${DATES}`, ''],
		['---\ncreated: 2020-01-01\n---\nb', 'created: 2020-01-01\nupdated: 2026-01-01', 'b\n']
	])('knows %j again', (text, raw_frontmatter, body) => {
		expect(isSavedAs(text, { raw_frontmatter, body })).toBe(true);
	});

	it.each([
		['plain more', undefined, 'plain\n'],
		['---\na: 2\n---\nbody', `a: 1\n${DATES}`, 'body\n'],
		['---\na: 1\n---\nbody', DATES, 'body\n'],
		['---\ncreated: 2020-01-01\n---\nb', DATES, 'b\n'],
		[' body', undefined, 'body\n'],
		['updated: 1\nb', undefined, 'b\n']
	])('does not take %j for saved', (text, raw_frontmatter, body) => {
		expect(isSavedAs(text, { raw_frontmatter, body })).toBe(false);
	});
});

describe('the text of the file', () => {
	const NOW = '2026-01-01 10:00';
	const as = (file: string) => {
		const above = /^\uFEFF*---\r?\n(?:[^]*?\n)??---\r?(?:\n|$)/.exec(file)?.[0] ?? '';
		return { before_body: above, body: file.slice(above.length), raw_frontmatter: 'not: looked at' };
	};

	it('is that of the daemon byte for byte', () => {
		for (const file of ['', 'a\r\n', '---\r\na: 1 # c\r\n\r\n---\r\nb  \r\n\r\n', '\uFEFF---\n---\n', '---\n---']) {
			expect(noteSource(as(file))).toBe(file);
		}
	});

	it.each([
		['plain', 'plain'],
		['---\na: 1\n---\nbody  ', `---\na: 1\ncreated: ${NOW}\nupdated: ${NOW}\n---\nbody  `],
		['\uFEFF---\r\nupdated:  "x" # c\r\n---', `\uFEFF---\r\nupdated:  "${NOW}" # c\r\ncreated: ${NOW}\r\n---`],
		['---\nupdated:\ncreated: x\n\n---\nb', `---\nupdated: ${NOW}\ncreated: x\n\n---\nb`],
		['---\n---\nb', `---\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`],
		['---\nupdated: [a]\n---\nb', '---\nupdated: [a]\n---\nb']
	])('knows %j again with its dates', (text, file) => {
		expect(isSavedAs(text, as(file))).toBe(true);
	});

	it.each([
		['plain', 'plain\n'],
		['a\nb', 'a\r\nb'],
		['a', '\uFEFFa'],
		['a  \nb', 'a\nb'],
		['---\na: 1\n---\nb', `---\na: 1\nupdated: ${NOW}\n---\nb\n`],
		['---\na: 1\n---\nb', `---\na:  1\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`],
		['---\na: 1\n---\nb', `---\na: 1\nb: ${NOW}\n---\nb`],
		['---\nupdated: x # one\n---\nb', `---\nupdated: ${NOW} # two\ncreated: ${NOW}\n---\nb`],
		['---\n"updated": x\n---\nb', `---\nupdated: ${NOW}\ncreated: ${NOW}\n---\nb`],
		['---\ncreated: x\n---\nb', `---\ncreated: x\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`],
		['---\nupdated: x\n---\nb', `---\nupdated: ${NOW}\ncreated: x\n---\nb`],
		['---\ncreated: x\nupdated: y\n---\nb', `---\ncreated: ${NOW}\nupdated: ${NOW}\n---\nb`]
	])('does not take %j for saved if the file is %j', (text, file) => {
		expect(isSavedAs(text, as(file))).toBe(false);
	});
});

it('has the lines of a file as the editor has them', () => {
	expect(linesAsHere('\uFEFFa\r\nb\rc\n\uFEFF')).toBe('a\nb\nc\n\uFEFF');
});

describe('lineBefore', () => {
	const file = `---\na: 1\n${DATES}\n---\none\n\n## Far\n`;

	it.each([
		['one\n\n## Far', 'one\n\n## Far\n', 3, 3],
		['one  \n\n## Far\n\n\n', 'one\n\n## Far\n', 3, 3],
		['---\na: 1\n---\none\n\n## Far', file, 8, 6],
		[file, file, 8, 8],
		['---\n---\nb', `---\n${DATES}\n---\nb\n`, 5, 3]
	])('finds the line of %j', (text, file, line, before) => {
		expect(lineBefore(text, file, line)).toBe(before);
	});

	it('finds none in another text, in the properties or behind the end', () => {
		expect(lineBefore('one\n## Far', 'one\n\n## Far\n', 3)).toBeNull();
		expect(lineBefore(file, file, 2)).toBeNull();
		expect(lineBefore(file, file, 9)).toBeNull();
	});
});
