import { history, moveLineDown, redo, redoDepth, undo, undoDepth } from '@codemirror/commands';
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

	it('takes no ending from lines that pasted ones replace, also if there are as many', () => {
		const paste = (file: string, text: string, from: number, to: number) => {
			const state = open(file);
			const spec = { changes: { from, to, insert: state.toText(text) }, userEvent: 'input.paste' };
			return fileText(change(state, spec));
		};
		expect(paste('here\rb\rc', 'x\ny\nz', 0, 8)).toBe('x\ny\nz');
		expect(paste('here\rb\rc', 'here\nb\nz', 0, 8)).toBe('here\nb\nz');
		expect(paste('a\nb\r\nc\r\n', 'x\ny', 2, 5)).toBe('a\nx\r\ny\r\n');
	});

	it('gives endings back also after a change behind them that is not in the history', () => {
		let state = open('aa\nbb\ncc\r\ndd\nee');
		state = change(state, { changes: { from: 4, to: 10 } });
		state = change(state, { changes: { from: state.doc.length, insert: 'TAIL\n' }, annotations: addedByOthers });
		expect(fileText(run(state, undo))).toBe('aa\nbb\ncc\r\ndd\neeTAIL\n');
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
		const back = change(state, replaceFile(state, kept, false));
		expect(fileText(back)).toBe(kept);
		expect(fileText(run(back, undo))).toBe(file);
		expect(fileText(run(run(back, undo), redo))).toBe(kept);
	});

	it.each([
		['a\r\nb\nhere', 'b new\nhere changed'],
		['here\n', '\uFEFFhere new\n'],
		['\uFEFFhere\r\n', 'here'],
		['\uFEFFa\rb', 'x\ny\r\n\uFEFF'],
		['a\r\nb', '']
	])('is there again just so in the place of %j', (file, kept) => {
		const state = open(file);
		const back = change(state, replaceFile(state, kept, true));
		expect(fileText(back)).toBe(kept);
		expect(fileText(run(back, undo))).toBe(file);
		expect(fileText(run(run(back, undo), redo))).toBe(kept);
	});

	it('does not turn the endings of the file into LF if an older app has kept it', () => {
		const state = open('\uFEFFa\r\nb\r\nc\nd\r\n');
		const back = change(state, replaceFile(state, 'a\nb\nnew\nc\nd\n', false));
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

/**
 * A file as a list of signs, of which each knows whether it is there. A line ending is one sign. So undo is to turn some on and off, and
 * nothing has a place that could get wrong.
 */
class Model {
	private signs: { text: string; isThere: boolean }[];
	mark: string;
	private readonly usual: string;
	readonly done: ModelEvent[] = [];
	readonly undone: ModelEvent[] = [];

	constructor(file: string) {
		this.mark = /^\uFEFF*/.exec(file)![0];
		this.signs = signsOf(file.slice(this.mark.length));
		const count = (end: string) => this.signs.filter(({ text }) => text === end).length;
		this.usual = count('\r\n') > count('\n') ? '\r\n' : '\n';
	}

	get there() {
		return this.signs.filter(({ isThere }) => isThere);
	}

	file = () => this.mark + this.there.map(({ text }) => text).join('');

	/** The ending of a line that comes at this place. */
	newEnd(at: number): string {
		const isEnd = ({ text }: { text: string }) => /[\r\n]/.test(text);
		const near = (this.there.slice(at).find(isEnd) ?? this.there.slice(0, at).findLast(isEnd))?.text;
		return near === undefined || near === '\r' ? this.usual : near;
	}

	/** `end` is the ending of new lines. */
	edit([from, to, typed]: Edit, end: string): ModelEvent {
		const added = [...typed].map((text) => ({ text: text === '\n' ? end : text, isThere: true }));
		const removed = this.there.slice(from, to);
		const above = from === 0 ? 0 : this.signs.indexOf(this.there[from - 1]) + 1;
		this.signs.splice(above, 0, ...added);
		for (const sign of removed) sign.isThere = false;
		return { added, removed, marks: [this.mark, this.mark] };
	}

	/** These do not touch each other, and are sorted. */
	editAll(edits: Edit[]): ModelEvent {
		const ends = edits.map(([from]) => this.newEnd(from));
		const events = edits.map((edit, index) => ({ edit, end: ends[index] })).reverse().map(({ edit, end }) => this.edit(edit, end));
		const all = (part: 'added' | 'removed') => events.flatMap((event) => event[part]);
		return { added: all('added'), removed: all('removed'), marks: [this.mark, this.mark] };
	}

	/** All of it is another text now. */
	replace(file: string): ModelEvent {
		const next = new Model(file);
		const event = { added: next.signs, removed: this.there, marks: [this.mark, next.mark] as [string, string] };
		for (const sign of event.removed) sign.isThere = false;
		this.signs = [...next.signs, ...this.signs];
		this.mark = next.mark;
		return event;
	}

	remember(event: ModelEvent, isJoined: boolean) {
		const last = isJoined ? this.done.pop() : undefined;
		this.done.push({
			added: [...(last?.added ?? []), ...event.added],
			removed: [...(last?.removed ?? []), ...event.removed],
			marks: [(last ?? event).marks[0], event.marks[1]]
		});
		this.undone.length = 0;
	}

	undo() {
		const event = this.done.pop()!;
		for (const sign of event.removed) sign.isThere = true;
		for (const sign of event.added) sign.isThere = false;
		this.mark = event.marks[0];
		this.undone.push(event);
	}

	redo() {
		const event = this.undone.pop()!;
		for (const sign of event.added) sign.isThere = true;
		for (const sign of event.removed) sign.isThere = false;
		this.mark = event.marks[1];
		this.done.push(event);
	}
}

type Edit = [from: number, to: number, typed: string];

interface ModelEvent {
	added: { text: string; isThere: boolean }[];
	removed: { text: string; isThere: boolean }[];
	marks: [string, string];
}

const signsOf = (text: string) => (text.match(/\r\n|[^]/g) ?? []).map((sign) => ({ text: sign, isThere: true }));

it('saves any file as it should be, also with changes by others, undo between them, pasted lines and reloads', () => {
	const roll = dice(11);
	const parts = ['a', 'b', ' ', '\uFEFF', '\t', '\u2028', 'é'];
	const breaks = ['\n', '\r\n', '\r'];
	const seen = { undo: 0, redo: 0, others: 0, reload: 0, same: 0, two: 0, joined: 0, unclear: 0 };
	for (let round = 0; round < 4000; round += 1) {
		const uneven = roll(3);
		let file = ['', '\uFEFF', ''][roll(3)];
		for (let count = roll(24); count > 0; count -= 1) {
			const next = roll(2) ? parts[roll(parts.length)] : breaks[uneven === 2 ? roll(3) : uneven === 1 ? roll(2) : 1];
			if (!(next === '\n' && file.endsWith('\r'))) file += next;
		}
		const extensions = history({ newGroupDelay: roll(2) ? 0 : 1e9 });
		const openHere = (text: string) => {
			const { doc, extension } = openFile(text);
			return EditorState.create({ doc, extensions: [extension, extensions] });
		};
		let [disk, state, model] = [file, openHere(file), new Model(file)];
		const steps: unknown[] = [file];
		for (let count = 0; count < 14; count += 1) {
			const length = model.there.length;
			const kind = roll(12);
			if (kind < 6 || kind === 11) {
				const isOthers = kind >= 4;
				const from = roll(length + 1);
				const to = roll(3) === 0 ? from : Math.min(length, from + roll(7));
				const old = state.doc.sliceString(from, to).split('\n').length - 1;
				// Those of others can be told from all that is around them, so that it is clear what comes before what.
				let typed = isOthers ? ['', 'P\nQ', 'R', 'S\n\nT'][roll(4)] : ['', 'x', '\n', 'y\n', 'p\nq\n\nr', '\uFEFF'][roll(6)];
				if (old > 0 && roll(3) === 0) {
					typed = isOthers ? `U${'\n'.repeat(old)}V` : Array.from({ length: old + 1 }, () => 'z').join('\n');
					seen.same += 1;
				}
				if (typed === '' && from === to) continue;
				const edits: Edit[] = [[from, to, typed]];
				if (roll(3) === 0 && to + 1 < length) {
					const second = to + 1 + roll(length - to);
					const end = Math.min(length, second + roll(4));
					edits.push([second, end, isOthers ? 'W\nX' : ['', 'v\nw'][roll(2)]]);
					seen.two += 1;
				}
				steps.push([isOthers ? 'others' : 'edit', ...edits]);
				const depth = undoDepth(state);
				state = change(state, {
					changes: edits.map(([from, to, typed]) => ({ from, to, insert: state.toText(typed) })),
					userEvent: edits.every(([, , typed]) => typed === '') ? 'delete.selection' : 'input.type',
					annotations: isOthers ? [addedByOthers] : []
				});
				const event = model.editAll(edits);
				if (isOthers) {
					seen.others += 1;
					// The history forgets what has become nothing.
					while (model.done.length > undoDepth(state)) model.done.pop();
					while (model.undone.length > redoDepth(state)) model.undone.pop();
				} else {
					const isJoined = depth > 0 && undoDepth(state) === depth;
					if (isJoined) seen.joined += 1;
					model.remember(event, isJoined);
				}
			} else if (kind < 9 && undoDepth(state) > 0) {
				steps.push('undo');
				seen.undo += 1;
				state = run(state, undo);
				model.undo();
			} else if (kind === 9 && redoDepth(state) > 0) {
				steps.push('redo');
				seen.redo += 1;
				state = run(state, redo);
				model.redo();
			} else if (kind === 10) {
				const kept = fileText(state);
				if (roll(2)) {
					steps.push('save');
					disk = kept;
					continue;
				}
				steps.push('reload');
				seen.reload += 1;
				[state, model] = [openHere(disk), new Model(disk)];
				state = change(state, replaceFile(state, kept, true));
				if (undoDepth(state) > 0) model.remember(model.replace(kept), false);
			}
			const wanted = model.file();
			const asLines = (text: string) => text.replace(/\r\n?/g, '\n');
			if (model.mark + state.doc.toString() !== asLines(wanted)) {
				// Two texts at one place: the history has put them in the other order.
				seen.unclear += 1;
				break;
			}
			if (fileText(state) !== wanted) expect(fileText(state), JSON.stringify(steps)).toBe(wanted);
		}
	}
	expect(Math.min(seen.undo, seen.redo, seen.others, seen.reload, seen.same, seen.two, seen.joined)).toBeGreaterThan(500);
	expect(seen.unclear).toBeLessThan(1000);
});

it('gives back the endings of far lines that are undone at once in the right order', () => {
	const file = 'abcd\r\nefghi\nz\r\n\r\n';
	const { doc, extension } = openFile(file);
	let state = EditorState.create({ doc, extensions: [extension, history()] });
	// The history joins all that comes from an input method.
	for (const changes of [{ from: 10, to: 11 }, { from: 0, insert: '12345678' }, { from: 12, to: 13 }]) {
		state = state.update({ changes, userEvent: 'input.type.compose' }).state;
	}
	expect(fileText(state)).toBe('12345678abcdefghiz\r\n\r\n');
	expect(undoDepth(state)).toBe(1);
	expect(fileText(run(state, undo))).toBe(file);
});
