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

/** The text of a list item without the lists in it. */
function itemText(item: Element): string {
	const copy = item.cloneNode(true) as Element;
	for (const list of copy.querySelectorAll('ul, ol')) list.remove();
	return key(copy.textContent ?? '');
}

/**
 * Which checkbox of a rendered note belongs to which task. A note can have checkboxes of its own
 * in HTML, and they look the same. So a box counts only if exactly as many boxes as tasks have its
 * text: a click must never change another task.
 */
export function matchTasks(note: Element, tasks: NoteTask[]): Map<Element, NoteTask> {
	const boxes = new Map<string, Element[]>();
	for (const box of note.querySelectorAll('input[type="checkbox"]')) {
		const item = box.closest('li');
		if (!item) continue;
		const text = itemText(item);
		boxes.set(text, [...(boxes.get(text) ?? []), box]);
	}
	const matches = new Map<Element, NoteTask>();
	for (const [text, same] of boxes) {
		const tasksOfText = tasks.filter((task) => key(task.content) === text);
		if (tasksOfText.length !== same.length) continue;
		same.forEach((box, index) => matches.set(box, tasksOfText[index]));
	}
	return matches;
}
