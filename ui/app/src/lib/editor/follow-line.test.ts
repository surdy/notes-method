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
	const at = (now: string[]) => {
		const text = Text.of(now);
		const from = followText(Text.of(saved), text, 2, 12, 'rocket');
		return from === null ? null : [text.lineAt(from).number, from - text.lineAt(from).from];
	};

	it('goes with what is new above and below', () => {
		expect(at(saved)).toEqual([2, 12]);
		expect(at(['new', ...saved])).toEqual([3, 12]);
		expect(at([...saved, 'new'])).toEqual([2, 12]);
		expect(at(['top', 'more: a rocket, a rocket', 'end'])).toEqual([2, 18]);
	});

	it('finds none if the text is another one', () => {
		expect(at(['top', 'a rocket, a racket', 'end'])).toBeNull();
		expect(at(['top'])).toBeNull();
		expect(at(['new', ...saved, 'new'])).toBeNull();
		expect(followText(Text.of(saved), Text.of(saved), 9, 0, 'top')).toBeNull();
	});
});
