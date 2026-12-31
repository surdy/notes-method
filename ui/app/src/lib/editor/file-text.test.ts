import { history, moveLineDown, redo, undo } from '@codemirror/commands';
import { EditorState, Transaction, type TransactionSpec } from '@codemirror/state';
import { describe, expect, it } from 'vitest';

import { fileText, openFile, replaceFile } from './file-text.ts';

function open(file: string): EditorState {
	const { doc, extension } = openFile(file);
	return EditorState.create({ doc, extensions: [extension, history({ newGroupDelay: 0 })] });
}

const addedByOthers = Transaction.addToHistory.of(false);
const change = (state: EditorState, spec: TransactionSpec) => state.update(spec).state;

function run(state: EditorState, command: typeof undo): EditorState {
	command({ state, dispatch: (tr) => (state = tr.state) });
	return state;
}

/** Each with one line that says `here`. */
const NOTES = [
	'here',
	'here\n',
	'\n\nhere\n\n\n',
	'a\r\nhere\r\nb\r\n',
	'a\r\nhere\r\nb',
	'a\nhere\r\nb\nc\r\n',
	'a\r\nb\r\nhere\nc\r\n\r\n',
	'a\rhere\rb\r',
	'a\nhere\rb\r\nc',
	'\uFEFFhere\r\n',
	'\uFEFF\uFEFFa\nhere',
	'---\r\na: 1 # c\r\n\r\n\r\n---\r\n\r\nhere  \r\n',
	'\uFEFF---\n---\nhere',
	'---\na: 1\n\n---\n\there \nhard  \nbreak\\\n',
	'\0here\0\n\v\f\x7f\x85\u2028\u2029\u00a0\u00ad\u200d\ufffd\uffff\ufffe\u202e\n',
	'e\u0301 here \u{1F469}\u200d\u{1F4BB}\n'
];

describe('a file in the editor', () => {
	it.each(NOTES)('%j is saved as it was', (file) => {
		const state = open(file);
		expect(state.doc.toString()).not.toMatch(/\r|^\uFEFF/);
		expect(fileText(state)).toBe(file);
		// Also after the selection moved.
		expect(fileText(change(state, { selection: { anchor: state.doc.length } }))).toBe(file);
	});

	it.each(NOTES)('%j is different only where something was typed', (file) => {
		const state = open(file);
		const at = state.doc.toString().indexOf('here');
		const typed = change(state, { changes: { from: at + 4, insert: ' x' } });
		expect(fileText(typed)).toBe(file.replace('here', 'here x'));
		const gone = change(typed, { changes: { from: at, to: at + 6 } });
		expect(fileText(gone)).toBe(file.replace('here', ''));
		const both = change(typed, { changes: [{ from: 0, insert: 'top ' }, { from: state.doc.length + 2, insert: 'end' }] });
		const [mark, text] = [/^\uFEFF*/.exec(file)![0], file.replace(/^\uFEFF*/, '')];
		expect(fileText(both)).toBe(`${mark}top ${text.replace('here', 'here x')}end`);
	});

	it.each([
		['here', 'he¶re'],
		['here\n', 'he¶re\n'],
		['a\r\nhere\r\nb\r\n', 'a\r\nhe\r\nre\r\nb\r\n'],
		['a\r\nhere', 'a\r\nhe\r\nre'],
		['a\r\nhere\nb\r\n', 'a\r\nhe\nre\nb\r\n'],
		['a\nhere\r\nb\n', 'a\nhe\r\nre\r\nb\n'],
		// A CR alone is not added, and the one that is there stays.
		['a\r\nhere\rb\r', 'a\r\nhe\r\nre\rb\r'],
		['here\r', 'he¶re\r']
	])('a new line in %j gets the ending of its line', (file, wanted) => {
		const state = open(file);
		const at = state.doc.toString().indexOf('here');
		const next = change(state, { changes: { from: at + 2, insert: state.toText('\n') } });
		expect(fileText(next)).toBe(wanted.replace('¶', '\n'));
		expect(fileText(run(next, undo))).toBe(file);
	});

	it('gives pasted lines the ending of the line they are in, whatever they had', () => {
		for (const pasted of ['1\n2\n3', '1\r\n2\r\n3', '1\r2\r3']) {
			const paste = (file: string) => {
				const state = open(file);
				return fileText(change(state, state.replaceSelection(pasted)));
			};
			expect(paste('a\r\n')).toBe('1\r\n2\r\n3a\r\n');
			expect(paste('a\n')).toBe('1\n2\n3a\n');
		}
	});

	it('keeps the endings of lines that a command writes again', () => {
		const state = open('a\r\n|1|2|\n|-|-|\r\n|3|4|\nb\r\n');
		const [from, to] = [2, state.doc.toString().indexOf('\nb')];
		const lines = ['| 1 | 2 |', '| - | - |', '| 3 | 4 |'];
		const written = change(state, { changes: { from, to, insert: lines.join('\n') } });
		expect(fileText(written)).toBe('a\r\n| 1 | 2 |\n| - | - |\r\n| 3 | 4 |\nb\r\n');
		// With one more line in the middle.
		const { doc } = written;
		const more = change(written, {
			changes: { from, to: doc.toString().indexOf('\nb'), insert: [lines[0], lines[1], 'new', lines[2]].join('\n') }
		});
		expect(fileText(more)).toBe('a\r\n| 1 | 2 |\n| - | - |\r\nnew\n| 3 | 4 |\nb\r\n');
	});

	it('gives each line its ending back with undo', () => {
		const file = 'a\nb\r\nc\rd\r\ne';
		let state = open(file);
		state = change(state, { changes: { from: 0, to: state.doc.length } });
		expect(fileText(state)).toBe('');
		state = change(state, { changes: { from: 0, insert: 'new' } });
		state = run(run(state, undo), undo);
		expect(fileText(state)).toBe(file);
		state = run(state, redo);
		expect(fileText(state)).toBe('');
		expect(fileText(run(state, undo))).toBe(file);
	});

	it('gives them back also if something else came between', () => {
		const file = 'a\nb\r\nc\rd\n';
		let state = open(file);
		state = change(state, { changes: { from: 2, to: 5 } });
		state = change(state, {
			changes: { from: 0, insert: 'x\ny' },
			annotations: addedByOthers
		});
		expect(fileText(state)).toBe('x\nya\n\rd\n');
		expect(fileText(run(state, undo))).toBe('x\nya\nb\r\nc\rd\n');
	});

	it('gives a break its ending back also if its line got longer meanwhile', () => {
		let state = open('a\nb\r\nc\n');
		state = change(state, { changes: { from: 3, to: 4 } });
		state = change(state, { changes: { from: 3, insert: 'x' }, annotations: addedByOthers });
		const back = fileText(run(state, undo));
		expect(['a\nbx\r\nc\n', 'a\nb\r\nxc\n']).toContain(back);
	});

	it('moves lines without a change to the others', () => {
		const state = open('a\r\nb\r\nc\n');
		expect(fileText(run(state, moveLineDown))).toBe('b\r\na\r\nc\n');
	});
});

describe('a kept text', () => {
	it.each([
		['a\nb\r\nc\r\n', 'a\r\nnew\nb\r\nc\r\n'],
		['a\r\nb', 'a\r\nb\r\nc\n'],
		['a\nb', 'a\r\nb'],
		['\uFEFFa\nb', '\uFEFFa\nb\nc'],
		['a\rb\r', 'a\rb\rc']
	])('takes the place of %j with its own endings', (file, kept) => {
		const state = open(file);
		const back = change(state, replaceFile(state, kept));
		expect(fileText(back)).toBe(kept);
		expect(fileText(run(back, undo))).toBe(file);
		expect(fileText(run(run(back, undo), redo))).toBe(kept);
	});

	it('does not turn the endings of the file into LF if an older app has kept it', () => {
		const state = open('\uFEFFa\r\nb\r\nc\nd\r\n');
		const back = change(state, replaceFile(state, 'a\nb\nnew\nc\nd\n'));
		expect(fileText(back)).toBe('\uFEFFa\r\nb\r\nnew\r\nc\nd\r\n');
	});
});

/** The same numbers each time. */
function dice(seed: number) {
	return (sides: number) => {
		seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
		return Math.floor((seed / 2 ** 32) * sides);
	};
}

it('saves any file with nothing but the changes, after random ones, undo and redo', () => {
	const roll = dice(7);
	const parts = ['a', 'bc', ' ', '\t', '\0', '\u00a0', '\u2028', 'é', '|', '---', '  '];
	const breaks = ['\n', '\r\n', '\r'];
	for (let round = 0; round < 3000; round += 1) {
		// Each is one place in the editor. So the file is known without what is tested here.
		let file: string[] = [];
		const uneven = roll(3);
		for (let count = roll(30); count > 0; count -= 1) {
			if (roll(3) > 0) file.push(...parts[roll(parts.length)]);
			else file.push(breaks[uneven === 2 ? roll(3) : uneven === 1 ? roll(2) : 1]);
			// These two would be one.
			if (file.at(-1) === '\n' && file.at(-2) === '\r') file.pop();
		}
		const mark = ['', '\uFEFF'][roll(2)];
		const isBreak = (it: string) => breaks.includes(it);
		const usual = file.filter((it) => it === '\r\n').length > file.filter((it) => it === '\n').length ? '\r\n' : '\n';
		let state = open(mark + file.join(''));
		const states = [mark + file.join('')];
		for (let step = 0; step < 8; step += 1) {
			const from = roll(file.length + 1);
			const to = roll(2) ? from : Math.min(file.length, from + roll(6));
			const typed = to > from && roll(2) ? '' : ['x', 'y\n', '\n', 'p\nq\n\nr', '', '\n\n'][roll(6)];
			if (to === from && typed === '') continue;
			const old = file.slice(from, to);
			const isLines = old.some(isBreak) && typed.includes('\n');
			// How a command that writes lines again is treated has its own tests.
			if (isLines) continue;
			const below = file.slice(from).find(isBreak);
			const near = below ?? file.slice(0, from).findLast(isBreak);
			const end = near === undefined || near === '\r' ? usual : near;
			file = [...file.slice(0, from), ...[...typed].map((it) => (it === '\n' ? end : it)), ...file.slice(to)];
			state = change(state, { changes: { from, to, insert: state.toText(typed) } });
			expect(fileText(state)).toBe(mark + file.join(''));
			states.push(mark + file.join(''));
		}
		for (let at = states.length - 2; at >= 0; at -= 1) {
			state = run(state, undo);
			expect(fileText(state)).toBe(states[at]);
		}
		for (let at = 1; at < states.length; at += 1) {
			state = run(state, redo);
			expect(fileText(state)).toBe(states[at]);
		}
	}
});
