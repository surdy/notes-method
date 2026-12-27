import type { NoteTask } from './api';

/** The letters and digits that the reader sees of a text in Markdown or of its HTML. */
function key(text: string): string {
	return text
		.replace(/!?\[\[(?:[^\]|]*\|)?([^\]]*)\]\]/g, '$1')
		.replace(/\]\([^()\s]*(?:\s+"[^"]*")?\)/g, ']')
		.replace(/<[^>]*>/g, '')
		.replace(/[^\p{L}\p{N}]/gu, '')
		.toLowerCase();
}

/** What comes before the text of a task, in any kind of list and also in quotes. */
const TASK_START = /^(?:\s|>|[-*+]\s|\d+[.)]\s)*\[.\]\s/u;

/** How many lines of the note may be shown as a box, by their text. */
function countLines(source: string): Map<string, number> {
	const counts = new Map<string, number>();
	for (const line of source.split(/\r\n?|\n/)) {
		if (!TASK_START.test(line) && !/<input/i.test(line)) continue;
		const text = key(line.replace(TASK_START, ''));
		counts.set(text, (counts.get(text) ?? 0) + 1);
	}
	return counts;
}

/** The text of a list item without the lists in it. */
function itemText(item: Element): string {
	const copy = item.cloneNode(true) as Element;
	for (const list of copy.querySelectorAll('ul, ol')) list.remove();
	return key(copy.textContent ?? '');
}

/**
 * Which checkbox of a rendered note belongs to which task. A note can have checkboxes of its own
 * in HTML, and they look the same. So a box counts only if exactly as many boxes as tasks have its
 * text: a click must never change another task. And only if no other line of the note has it: that
 * one can be the box, while the task is in a comment or in code, where it is not shown as a box.
 */
export function matchTasks(note: Element, tasks: NoteTask[], source: string): Map<Element, NoteTask> {
	const boxes = new Map<string, Element[]>();
	for (const box of note.querySelectorAll('input[type="checkbox"]')) {
		const item = box.closest('li');
		if (!item) continue;
		const text = itemText(item);
		boxes.set(text, [...(boxes.get(text) ?? []), box]);
	}
	const lines = countLines(source);
	const matches = new Map<Element, NoteTask>();
	for (const [text, same] of boxes) {
		const tasksOfText = tasks.filter((task) => key(task.content) === text);
		if (tasksOfText.length !== same.length || lines.get(text) !== same.length) continue;
		same.forEach((box, index) => matches.set(box, tasksOfText[index]));
	}
	return matches;
}
