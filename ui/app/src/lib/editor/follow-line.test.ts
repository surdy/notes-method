import { readFileSync } from 'node:fs';
import { Text } from '@codemirror/state';
import { describe, expect, it } from 'vitest';
import { followLine, followText } from './follow-line';

const SAVED = ['top', '', '## Far', 'b', '', 'end'];
const follow = (now: string[], name = 'Far', saved = SAVED, line = saved.indexOf('## Far') + 1) => followLine(Text.of(saved), Text.of(now), line, name);

describe('followLine', () => {
	it('finds a line whatever is new above or below it', () => {
		expect(follow(SAVED)).toBe(3);
		expect(follow([...SAVED, 'new', '# New'])).toBe(3);
		expect(follow(['new', 'new', ...SAVED])).toBe(5);
		expect(follow(['top', 'new', '', '## Far', 'b', '', 'end'])).toBe(4);
		expect(follow(['', '## Far', 'b', '', 'end'])).toBe(2);
		expect(follow(['## Far', 'b', '', 'end'])).toBe(1);
	});

	it('finds none where the text is another one', () => {
		expect(follow(['top', '', '## Farther', 'b', '', 'end'])).toBeNull();
		expect(follow(['top', '', 'b', '', 'end'])).toBeNull();
		expect(follow(['new', '', '## Far', 'b', '', 'new'])).toBeNull();
		expect(follow([''])).toBeNull();
		expect(followLine(Text.of(SAVED), Text.of(SAVED), 0, 'Far')).toBeNull();
	});

	it('finds none if there could be another place of the name', () => {
		for (const new_ of ['# Caf\u0065\u0301', '> - # x', '===', '---', '<h1>x</h1>', '%%', '```']) {
			expect(follow(['new', new_, '', ...SAVED]), new_).toBeNull();
		}
		// The underline makes a heading of a line that is not new.
		expect(follow(['top', '===', '', '## Far', 'b', '', 'end'])).toBeNull();
		const block = ['before', '', 'block ^id', '', 'end'];
		expect(follow([...block, '', 'new'], '^id', block, 3)).toBe(3);
		expect(follow(['new', '', ...block], '^id', block, 3)).toBe(5);
		expect(follow([...block, '', 'new block ^id'], '^id', block, 3)).toBeNull();
		expect(follow(['new ^x', '', ...block], '^id', block, 3)).toBeNull();
	});

	// Written by `followed_lines.rs`, which reads the texts with the parser of the daemon.
	it('finds the line of the parser or none', () => {
		const file = process.env.FOLLOWED_LINES ?? new URL('./follow-line.cases.json', import.meta.url);
		const cases: [string, string, string, number, number | null][] = JSON.parse(readFileSync(file, 'utf8'));
		const wrong: unknown[] = [];
		let [followed, kept] = [0, 0];
		for (const [saved, now, name, line, after] of cases) {
			const found = followLine(Text.of(saved.split('\n')), Text.of(now.split('\n')), line, name);
			if (after !== null) kept += 1;
			if (found !== null) followed += 1;
			if (found !== null && found !== after) wrong.push([saved, now, name, line, after, found]);
		}
		if (process.env.FOLLOWED_LINES) console.log(cases.length, 'kept', kept, 'followed', followed, 'wrong', wrong.length, wrong.sort((a, b) => JSON.stringify(a).length - JSON.stringify(b).length).slice(0, 15).map((it) => JSON.stringify(it)).join('\n'));
		expect(wrong.slice(0, 5)).toEqual([]);
		expect(followed).toBeGreaterThan(cases.length / 10);
	});
});

describe('followText', () => {
	const saved = ['top', 'a rocket, a rocket', 'end'];
	/** The line, and the column there if it is known. */
	const at = (now: string[], before = saved, line = 2, column: number | null = 12, part = 'rocket') => {
		const text = Text.of(now);
		const place = followText(Text.of(before), text, line, column, part);
		if (place && place.from !== null) expect(text.sliceString(place.from, place.from + part.length)).toBe(part);
		return place && [place.line, place.from === null ? null : place.from - text.line(place.line).from];
	};

	it('goes with what is new above or below it', () => {
		expect(at(saved)).toEqual([2, 12]);
		expect(at(['new', ...saved])).toEqual([3, 12]);
		expect(at([...saved, 'new'])).toEqual([2, 12]);
		expect(at(['top', 'more: a rocket, a rocket', 'end'])).toEqual([2, 18]);
		expect(at(['top', 'a rocket, a rocket or so', 'end'])).toEqual([2, 12]);
	});

	it('knows only the line if another one could be meant', () => {
		// More text below is no more text above.
		expect(at(['xxxx', 'rocket', 'rocket', 'abcdef'], ['head', 'rocket', 'rocket'], 2, 0)).toEqual([2, null]);
		// One of them is gone, and it can be either.
		expect(at(['rocket', 'end'], ['rocket', 'rocket', 'end'], 1, 0)).toEqual([1, null]);
		expect(at(['rocket', 'end'], ['rocket', 'rocket', 'end'], 2, 0)).toEqual([1, null]);
		expect(at(['rocket', 'new'], ['rocket', 'rocket', 'end'], 1, 0)).toEqual([1, null]);
		expect(at(['top', 'a rocket', 'end'])).toEqual([2, null]);
		// A new one can be before it or behind it.
		expect(at(['rocket rocket a c'], ['rocket a b'], 1, 0)).toEqual([1, null]);
		expect(at(['top', 'a rocket, a racket', 'end'])).toEqual([2, null]);
		expect(at(['new', ...saved, 'new'])).toEqual([3, null]);
		expect(at(['top'])).toEqual([1, null]);
		expect(at(['a rocket, a rocket', 'x', 'x', 'x'], ['x', 'a rocket, a rocket', 'y', 'y'])).toEqual([1, null]);
		// They can overlap, and it can be the first pair or the second one.
		expect(at(['head', 'red red red', 'end'], ['head', 'red red', 'end'], 2, 0, 'red red')).toEqual([2, null]);
		expect(at(['new', 'red red red'], ['red red red'], 1, 4, 'red red')).toEqual([2, 4]);
		// The daemon does not know which one it is.
		expect(at(['new', ...saved], saved, 2, null)).toEqual([3, null]);
	});

	it('finds none where it was not', () => {
		expect(at(saved, saved, 9)).toBeNull();
		expect(at(saved, saved, 2, 3)).toBeNull();
	});
});
