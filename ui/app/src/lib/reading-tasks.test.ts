// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import type { NoteTask } from './api';
import { matchTasks } from './reading-tasks';

const BOX = '<input type="checkbox" disabled="">';

function matched(
	html: string,
	contents: string[],
	source = contents.map((content) => `- [ ] ${content}`).join('\n')
) {
	const note = document.createElement('div');
	note.innerHTML = html;
	const tasks = contents.map((content) => ({ content }) as NoteTask);
	const matches = matchTasks(note, tasks, source);
	return [...note.querySelectorAll('input')].map((box) => {
		const task = matches.get(box);
		return task ? tasks.indexOf(task) : null;
	});
}

describe('matchTasks', () => {
	it('finds the task of each checkbox', () => {
		const html = `<ul><li>${BOX} One<ul><li>${BOX} <em>Two</em> <a href="#">b</a></li></ul></li>
			<li><p>${BOX} See <a href="https://x.example/">site</a> &amp; more 📅 2026-01-01</p></li></ul>`;
		expect(
			matched(html, ['One', '*Two* [[a|b]]', 'See [site](https://x.example/) & more 📅 2026-01-01'])
		).toEqual([0, 1, 2]);
	});

	it('is not misled by checkboxes that the note has in HTML', () => {
		expect(matched(`${BOX}<ul><li>${BOX} own</li><li>${BOX} One</li></ul>`, ['One'])).toEqual([
			null,
			null,
			0
		]);
	});

	it('keeps the order of tasks with the same text, and takes none if there is one box more', () => {
		const item = `<li>${BOX} Same</li>`;
		expect(matched(`<ul>${item}${item}</ul>`, ['Same', 'Same'])).toEqual([0, 1]);
		expect(matched(`<ul>${item}${item}</ul>`, ['Same'])).toEqual([null, null]);
	});

	it.each(['* [ ] Same', '+ [ ] Same', '1. [ ] Same', '> - [ ] *Same*', '<li><input type="checkbox"> Same</li>'])(
		'takes none if the task is hidden and the box can be of another line: %s',
		(other) => {
			const source = `${other}\n\n<!--\n- [ ] Same\n-->\n`;
			expect(matched(`<ul><li>${BOX} Same</li></ul>`, ['Same'], source)).toEqual([null]);
		}
	);
});
