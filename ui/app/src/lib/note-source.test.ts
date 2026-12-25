import { describe, expect, it } from 'vitest';

import { isSavedAs } from './note-source.ts';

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
