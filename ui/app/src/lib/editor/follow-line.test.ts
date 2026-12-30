import { Text } from '@codemirror/state';
import { describe, expect, it } from 'vitest';
import { followLine } from './follow-line';

const SAVED = ['top', 'a', '## Far', 'b', 'end'];
const follow = (now: string[], name = 'Far', saved = SAVED) => followLine(Text.of(saved), Text.of(now), saved.indexOf('## Far') + 1, name);

describe('followLine', () => {
	it('finds a line whatever is new above or below it', () => {
		expect(follow(SAVED)).toBe(3);
		expect(follow([...SAVED, 'new', 'new'])).toBe(3);
		expect(follow(['top', 'a', '## Far', 'other'])).toBe(3);
		expect(follow(['new', 'new', ...SAVED])).toBe(5);
		expect(follow(['a', '## Far', 'b', 'end'])).toBe(2);
		expect(follow(['## Far', 'b', 'end'])).toBe(1);
	});

	it('finds none where the text is another one', () => {
		expect(follow(['top', 'a', '## Farther', 'b', 'end'])).toBeNull();
		expect(follow(['top', 'a', 'b', 'end'])).toBeNull();
		expect(follow(['new', 'a', '## Far', 'b', 'new'])).toBeNull();
		expect(follow([''])).toBeNull();
	});

	it('finds none if the name is also in what is new above', () => {
		expect(follow(['new', '# *F*ar', 'a', '## Far', 'b', 'end'])).toBeNull();
		expect(follow(['new', '# far', 'a', '## Far', 'b', 'end'], 'Top#Far')).toBeNull();
		expect(follow(['new', 'x ^id', 'a', '## Far', 'b', 'end'], '^id')).toBeNull();
		// Below, the first one is still the one that is meant.
		expect(follow([...SAVED, '## Far'])).toBe(3);
	});

	it('counts no line for the top and for the end', () => {
		expect(follow(['## Far', 'x'], 'Far', ['## Far', 'x', '## Far', 'x'])).toBe(1);
		expect(followLine(Text.of(['x', 'x', 'x']), Text.of(['x', 'x']), 3, 'y')).toBeNull();
		expect(followLine(Text.of(SAVED), Text.of(SAVED), 0, 'Far')).toBeNull();
	});
});
