// @vitest-environment jsdom
import { history, undo } from '@codemirror/commands';
import { EditorView } from '@codemirror/view';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { NoteTask } from '$lib/api';
import { TASK_BOX_CASES } from '../task-box-cases';
import { createOFMDecorations, refreshTaskBoxes } from './ofm-decorations';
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
	const view = new EditorView({ doc: body, extensions: [extension, history()], parent: document.body });
	views.push(view);
	const boxes = [...view.contentDOM.querySelectorAll('input')];
	return { view, boxes, looks: boxes.map((it) => (it.indeterminate ? 'dash' : it.checked ? 'tick' : 'empty')), onTaskToggle, groups };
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

	it('are not there with an emoji of more than one character, as in the reading view', () => {
		const { boxes, view } = open(['- [🎉] a', '- [👨‍👩‍👧] b', '- [☀️] c', '- [☀] d'], []);
		expect(boxes).toHaveLength(1);
		expect(view.contentDOM.textContent).toContain('- [🎉] a- [👨‍👩‍👧] b- [☀️] c');
	});

	it('replace the brackets with the character, and nothing else', () => {
		const { view } = open(['- [ ] a', '\t* [é] b [x]', '- [☀] c'], []);
		const shown = [...view.contentDOM.querySelectorAll('.cm-line')].map((it) => it.textContent);
		expect(shown).toEqual(['-  a', '\t*  b [x]', '-  c']);
	});

	it('cannot be clicked if another line is the same', () => {
		const saved = [' ', ' ', ' '].map((character) => ({ character, group: 'open' as const }));
		const { boxes, onTaskToggle } = open(['- [ ] a', '- [ ] b', '- [ ] a'], saved);
		expect(boxes.map(({ disabled }) => disabled)).toEqual([true, false, true]);
		expect(boxes[0].title).toBe('Another line is the same as this task');
		boxes[0].click();
		expect(onTaskToggle).not.toHaveBeenCalled();
	});

	it('change with the statuses of the vault, and nothing else does', () => {
		const { view, groups } = open(['- [d] a', '- [ ] b'], [{ character: 'd', group: 'done' }, { character: ' ', group: 'open' }]);
		view.dispatch({ changes: { from: 7, insert: 'more' }, selection: { anchor: 3 } });
		const [text, box] = [view.state.doc.toString(), () => view.contentDOM.querySelector('input')!];
		expect(box().checked).toBe(true);
		groups.set('d', 'open');
		view.dispatch({ effects: refreshTaskBoxes.of(null) });
		expect([box().checked, box().indeterminate]).toEqual([false, true]);
		expect([view.state.doc.toString(), view.state.selection.main.anchor]).toEqual([text, 3]);
		undo(view);
		expect(view.state.doc.toString()).toBe('- [d] a\n- [ ] b');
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
