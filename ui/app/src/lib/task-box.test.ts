import { describe, expect, it } from 'vitest';
import { taskBox } from './task-box';
import { TASK_BOX_CASES } from './task-box-cases';

describe('the box of a task', () => {
	it.each(TASK_BOX_CASES)('[$character] in the group $group', ({ character, group, box, next }) => {
		expect(taskBox(character, group)).toEqual({ box, next });
	});

	it('goes by the group of the vault, also for one that is built in', () => {
		expect(taskBox('x', 'open')).toEqual({ box: 'dash', next: 'done' });
		expect(taskBox('/', 'done')).toEqual({ box: 'tick', next: 'todo' });
	});

	it('goes by the usual statuses if the group is not known', () => {
		const boxes = ['', ' ', 'x', 'X', '-', '/', '!', 'é'].map((character) => taskBox(character).box);
		expect(boxes).toEqual(['empty', 'empty', 'tick', 'tick', 'tick', 'dash', 'dash', 'dash']);
	});
});
