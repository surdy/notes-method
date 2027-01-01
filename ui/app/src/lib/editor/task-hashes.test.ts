import { describe, expect, it } from 'vitest';
import type { NoteTask } from '$lib/api';
import { buildTaskHashes, uniqueTaskHashes } from './task-hashes';

/** As the daemon answers. `lines` are those that it takes for tasks, counted from 1. */
function hashes(body: string, lines: number[]) {
	const tasks = lines.map(
		(line) =>
			({
				status_char: ' ',
				status_group: 'open',
				content: '',
				position: { line, column: 1, offset: 0, length: 0 },
				content_hash: `hash of ${line}`
			}) satisfies NoteTask
	);
	return Object.fromEntries(buildTaskHashes({ body, tasks }));
}

describe('buildTaskHashes', () => {
	it.each(['- [ ] run `x`', '* [ ] a', '+ [ ] a', '```\n- [ ] a\n```'])(
		'gives no hash to what is no task for the daemon: %s',
		(other) => {
			const line = other.split('\n').length + 1;
			expect(hashes(`${other}\n- [ ] b\n`, [line])).toEqual({ '- [ ] b': `hash of ${line}` });
		}
	);

	it('is not misled by a task with a mark that the editor does not know', () => {
		expect(hashes('- [?] a\r\n- [ ] b\r\n', [1, 2])).toEqual({
			'- [?] a': 'hash of 1',
			'- [ ] b': 'hash of 2'
		});
	});

	it('gives none to a line of the daemon that is two for the editor, and leaves the others theirs', () => {
		expect(hashes('- [ ] a\r- [ ] b\n\n- [ ] c\n', [1, 3])).toEqual({ '- [ ] c': 'hash of 3' });
	});

	it('knows the first line of a file with a byte order mark', () => {
		expect(hashes('\uFEFF- [ ] a\r\n', [1])).toEqual({ '- [ ] a': 'hash of 1' });
	});
});

describe('uniqueTaskHashes', () => {
	it.each([
		['- [ ] a\n\n<!--\n- [ ] a\n-->\n- [ ] b', ['- [ ] b']],
		['---\nk: |\n- [ ] a\n---\n- [ ] a\n- [ ] b', ['- [ ] b']],
		// Equal once it is saved.
		['- [ ] a\n- [ ] a \n- [ ] b', ['- [ ] b']],
		['- [ ] a\n- [ ] a\t \r\n- [ ] b', ['- [ ] b']],
		// Saving leaves a no-break space.
		['- [ ] a\n- [ ] a\u00a0\n- [ ] b', ['- [ ] a', '- [ ] b']],
		['- [ ] a\n  - [ ] a\n- [x] a\n- [ ] b', ['- [ ] a', '- [ ] b']],
		['text\ntext\n\n\n- [ ] a', ['- [ ] a']]
	])('has no line that is there twice: %j', (text, expected) => {
		const hashes = new Map([
			['- [ ] a', '1'],
			['- [ ] b', '2']
		]);
		const unique = uniqueTaskHashes(hashes, text.split('\n'));
		expect([...unique.keys()].filter((line) => text.split('\n').includes(line))).toEqual(expected);
	});
});
