/**
 * The box of a task and what a click on it asks for: number 19 in `docs/obsidian-differences.md`. A ticked box would be
 * misleading for something that is not done.
 */
export type TaskBox = { box: 'empty' | 'tick' | 'dash'; next: 'done' | 'todo' };
export type TaskGroup = 'open' | 'done';

/** `group` is the one of the vault. Without it, the statuses count that every vault has. */
export function taskBox(character: string, group?: TaskGroup): TaskBox {
	if (character === ' ' || character === '') return { box: 'empty', next: 'done' };
	const isDone = group ? group === 'done' : /^[xX-]$/.test(character);
	return isDone ? { box: 'tick', next: 'todo' } : { box: 'dash', next: 'done' };
}
