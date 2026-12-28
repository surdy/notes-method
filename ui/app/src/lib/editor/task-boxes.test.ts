// @vitest-environment jsdom
import { EditorView } from '@codemirror/view';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { NoteTask } from '$lib/api';
import { TASK_BOX_CASES } from '../task-box-cases';
import { createOFMDecorations } from './ofm-decorations';
import { buildTaskGroups, buildTaskHashes } from './task-hashes';

const views: EditorView[] = [];
afterEach(() => views.splice(0).forEach((view) => view.destroy()));

/** The boxes of the editor. `saved` are the statuses as the daemon has them, by line. */
function open(lines: string[], saved: { character: string; group: 'open' | 'done' }[], isNew = true) {
	const body = lines.join('\n');
	const tasks = saved.map(({ character, group }, at) => ({
		...{ status_char: character, status_group: group, content: '', content_hash: `hash ${at}` },
		position: { line: at + 1, column: 1, offset: 0, length: 0 }
	})) satisfies NoteTask[];
	const onTaskToggle = vi.fn();
	const [hashes, groups] = [buildTaskHashes({ body, tasks }), buildTaskGroups({ tasks })];
	const extension = createOFMDecorations({
		...{ notes: () => [], onNavigate: () => {}, onTaskToggle, taskHashes: () => hashes },
		taskGroups: isNew ? () => groups : undefined
	});
	const view = new EditorView({ doc: body, extensions: extension, parent: document.body });
	views.push(view);
	const boxes = [...view.contentDOM.querySelectorAll('input')];
	return { view, boxes, looks: boxes.map((it) => (it.indeterminate ? 'dash' : it.checked ? 'tick' : 'empty')), onTaskToggle };
}

describe('the boxes of the editor', () => {
	it('are those of the reading view, and ask for the same change', () => {
		const lines = TASK_BOX_CASES.map(({ character }, at) => `- [${character}] task ${at}`);
		const { boxes, looks, onTaskToggle } = open(lines, TASK_BOX_CASES);
		expect(looks).toEqual(TASK_BOX_CASES.map(({ box }) => box));
		for (const [at, { character, next }] of TASK_BOX_CASES.entries()) {
			boxes[at].click();
			expect(onTaskToggle, character).toHaveBeenLastCalledWith(`hash ${at}`, next);
			expect(boxes[at].dataset.task).toBe(character.trim());
		}
		expect(onTaskToggle).toHaveBeenCalledTimes(TASK_BOX_CASES.length);
	});

	it('go by the usual statuses until the note is saved, and cannot be clicked', () => {
		const usual = TASK_BOX_CASES.filter(({ isOwn }) => !isOwn);
		const { boxes, looks } = open([...usual.map(({ character }) => `* [${character}] new`), '  + [d] new', '- [?]'], []);
		expect(looks).toEqual([...usual.map(({ box }) => box), 'dash', 'dash']);
		expect(boxes.every(({ disabled }) => disabled)).toBe(true);
	});

	it('are not made of links and other text', () => {
		const { boxes, view } = open(['- [1](https://a.example)', '- [[note]]', '- []', '- [ab] x', 'a [x] b', '- [?]x'], []);
		expect(boxes).toHaveLength(0);
		expect(view.contentDOM.textContent).toContain('[1](https://a.example)');
	});

	it('are as before without the hidden setting', () => {
		const lines = ['- [ ] a', '- [x] b', '- [-] c', '- [/] d', '- [?] e'];
		const saved = [' ', 'x', '-', '/'].map((character) => ({ character, group: 'open' as const }));
		const { boxes, looks, onTaskToggle } = open(lines, saved, false);
		expect(looks).toEqual(['empty', 'tick', 'empty', 'dash']);
		boxes[2].click();
		expect(onTaskToggle).toHaveBeenCalledWith('hash 2', 'done');
		expect(boxes[2].dataset.task).toBeUndefined();
	});
});
