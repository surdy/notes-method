import { describe, expect, it } from 'vitest';

import { isSavedAs, lineBefore } from './note-source.ts';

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
