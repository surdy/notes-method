import { describe, expect, it } from 'vitest';
import { taskBox } from './task-box';

describe('the box of a task', () => {
	it.each([
		[' ', 'open', 'empty', 'done'],
		['x', 'done', 'tick', 'todo'],
		['X', 'done', 'tick', 'todo'],
		['-', 'done', 'tick', 'todo'],
		['/', 'open', 'dash', 'done'],
		['b', 'open', 'dash', 'done'],
		['?', 'open', 'dash', 'done'],
		// Of a vault that has its own.
		['d', 'done', 'tick', 'todo'],
		['x', 'open', 'dash', 'done']
	] as const)('[%s] in the group %s', (character, group, box, next) => {
		expect(taskBox(character, group)).toEqual({ box, next });
	});

	it('goes by the usual statuses if the group is not known', () => {
		const boxes = ['', ' ', 'x', 'X', '-', '/', '!', 'é'].map((character) => taskBox(character).box);
		expect(boxes).toEqual(['empty', 'empty', 'tick', 'tick', 'tick', 'dash', 'dash', 'dash']);
	});
});
