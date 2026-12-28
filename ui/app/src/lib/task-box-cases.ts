import type { TaskBox, TaskGroup } from './task-box';

/**
 * Every kind of status, the group that the daemon says for it, and what both views show and ask for. For the tests of the
 * reading view and of the editor. `isOwn`: only `[task_statuses]` of the vault says so, or it is not built in.
 */
export const TASK_BOX_CASES: { character: string; group: TaskGroup; box: TaskBox['box']; next: TaskBox['next']; isOwn?: true }[] = [
	{ character: ' ', group: 'open', box: 'empty', next: 'done' },
	{ character: 'x', group: 'done', box: 'tick', next: 'todo' },
	{ character: 'X', group: 'done', box: 'tick', next: 'todo' },
	{ character: '-', group: 'done', box: 'tick', next: 'todo' },
	{ character: '/', group: 'open', box: 'dash', next: 'done' },
	{ character: 'b', group: 'open', box: 'dash', next: 'done' },
	{ character: 'B', group: 'open', box: 'dash', next: 'done' },
	{ character: 'w', group: 'open', box: 'dash', next: 'done' },
	{ character: 'W', group: 'open', box: 'dash', next: 'done' },
	{ character: 'h', group: 'open', box: 'dash', next: 'done' },
	{ character: 'H', group: 'open', box: 'dash', next: 'done' },
	{ character: '!', group: 'open', box: 'dash', next: 'done', isOwn: true },
	{ character: 'd', group: 'done', box: 'tick', next: 'todo', isOwn: true },
	{ character: '?', group: 'open', box: 'dash', next: 'done', isOwn: true },
	{ character: 'é', group: 'done', box: 'tick', next: 'todo', isOwn: true },
	{ character: '☀', group: 'open', box: 'dash', next: 'done', isOwn: true }
];
