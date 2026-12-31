/**
 * The editor has lines, and knows no line endings, and no byte order mark. Here is what the file has between and before them, so that a
 * note is saved as it was, except for what the user has changed.
 *
 * Each line keeps its own ending when text above it comes or goes, and gets it back with undo. A new line gets that of the line it is
 * in. A CR alone ends a line for the editor but not for the daemon and most programs, so it stays where it is and is never added.
 */
import { invertedEffects } from '@codemirror/commands';
import {
	MapMode,
	StateEffect,
	StateField,
	Text,
	type EditorState,
	type Extension,
	type Transaction,
	type TransactionSpec
} from '@codemirror/state';

const ENDINGS = ['\n', '\r\n', '\r'];
const [LF, CRLF, CR] = [0, 1, 2];

interface FileText {
	mark: string;
	/** What the note has in most lines: `LF` or `CRLF`. */
	usual: number;
	/** What is behind each line but the last one. Null if that is `usual` for all. */
	ends: Uint8Array | null;
}

/** The lines of a file for the editor, and what else is in it. */
function read(file: string): { doc: Text; rest: FileText } {
	const mark = /^\uFEFF*/.exec(file)![0];
	const text = file.slice(mark.length);
	if (!text.includes('\r')) return { doc: Text.of(text.split('\n')), rest: { mark, usual: LF, ends: null } };
	const lines: string[] = [];
	const found: number[] = [];
	const count = [0, 0, 0];
	let from = 0;
	for (const { 0: end, index } of text.matchAll(/\r\n?|\n/g)) {
		const kind = ENDINGS.indexOf(end);
		lines.push(text.slice(from, index));
		found.push(kind);
		count[kind] += 1;
		from = index + end.length;
	}
	lines.push(text.slice(from));
	const usual = count[CRLF] > count[LF] ? CRLF : LF;
	const ends = count[usual] === found.length ? null : Uint8Array.from(found);
	return { doc: Text.of(lines), rest: { mark, usual, ends } };
}

/** What line endings are from now on, by the places of the breaks in the new text. */
const setEnds = StateEffect.define<{ places: number[]; ends: number[] }>({
	map: ({ places, ends }, changes) => {
		const kept = { places: [] as number[], ends: [] as number[] };
		places.forEach((place, index) => {
			const now = changes.mapPos(place, 1, MapMode.TrackAfter);
			if (now === null) return;
			kept.places.push(now);
			kept.ends.push(ends[index]);
		});
		return kept;
	}
});

const allUsual = (count: number, usual: number) => new Uint8Array(count).fill(usual);

/** The endings of the lines that a change puts in the place of `old`, whose own are `ends`. `near` is for those that are new. */
function endsOf(lines: Text, old: Text, ends: Uint8Array, near: number): Uint8Array {
	const [count, before] = [lines.lines - 1, ends.length];
	if (count === before) return ends;
	const result = new Uint8Array(count).fill(near);
	if (count === 0 || before === 0) return result;
	// Commands and widgets also replace lines that stay the same.
	const [now, was] = [lines.toJSON(), old.toJSON()];
	const most = Math.min(count, before);
	let above = 0;
	while (above < most && now[above] === was[above]) above += 1;
	let below = 0;
	while (below < most - above && now[count - below] === was[before - below]) below += 1;
	result.set(ends.subarray(0, above));
	result.set(ends.subarray(before - below), count - below);
	return result;
}

/** What is at this line, or for the last one above it. */
function endNear(ends: Uint8Array, line: number, usual: number): number {
	const end = ends[Math.min(line, ends.length) - 1];
	return end === undefined || end === CR ? usual : end;
}

function update(value: FileText, tr: Transaction): FileText {
	const given = tr.effects.filter((effect) => effect.is(setEnds));
	if (!tr.docChanged || (value.ends === null && given.length === 0)) return value;
	const old = value.ends ?? allUsual(tr.startState.doc.lines - 1, value.usual);
	const { doc: before } = tr.startState;
	const ends = new Uint8Array(tr.newDoc.lines - 1);
	let [from, to] = [0, 0];
	tr.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
		const first = before.lineAt(fromA).number;
		const last = toA === fromA ? first : before.lineAt(toA).number;
		const same = old.subarray(from, first - 1);
		ends.set(same, to);
		to += same.length;
		const added = endsOf(inserted, before.slice(fromA, toA), old.subarray(first - 1, last - 1), endNear(old, first, value.usual));
		ends.set(added, to);
		to += added.length;
		from = last - 1;
	}, true);
	ends.set(old.subarray(from), to);
	for (const { value: { places, ends: kinds } } of given) {
		places.forEach((place, index) => {
			const line = tr.newDoc.lineAt(place);
			if (line.to === place && line.number < tr.newDoc.lines) ends[line.number - 1] = kinds[index];
		});
	}
	return { ...value, ends };
}

/** What undo has to give back: the endings of the lines that this takes away. */
function lost(tr: Transaction): StateEffect<unknown>[] {
	const value = tr.startState.field(field, false);
	if (!value || !tr.docChanged) return [];
	if (value.ends === null && !tr.effects.some((effect) => effect.is(setEnds))) return [];
	const { doc } = tr.startState;
	const places: number[] = [];
	const ends: number[] = [];
	tr.changes.iterChanges((from, to) => {
		if (from === to) return;
		for (let line = doc.lineAt(from); line.to < to; line = doc.line(line.number + 1)) {
			places.push(line.to);
			ends.push(value.ends?.[line.number - 1] ?? value.usual);
		}
	}, true);
	return places.length > 0 ? [setEnds.of({ places, ends })] : [];
}

const field = StateField.define<FileText>({
	create: () => ({ mark: '', usual: LF, ends: null }),
	update
});

/** The text of a file for a new editor state. */
export function openFile(file: string): { doc: Text; extension: Extension } {
	const { doc, rest } = read(file);
	return { doc, extension: [field.init(() => rest), invertedEffects.of(lost)] };
}

/** The file with what the editor has now. */
export function fileText(state: EditorState): string {
	const { mark, usual, ends } = state.field(field);
	const { doc } = state;
	if (ends === null) return mark + doc.sliceString(0, doc.length, ENDINGS[usual]);
	const parts = [mark];
	let line = 0;
	for (const text of doc.iterLines()) {
		parts.push(text, line < ends.length ? ENDINGS[ends[line]] : '');
		line += 1;
	}
	return parts.join('');
}

/** Puts another text of the same file in the place of all that is there, with its line endings. */
export function replaceFile(state: EditorState, file: string): TransactionSpec {
	const { doc, rest } = read(file);
	const changes = { from: 0, to: state.doc.length, insert: doc };
	// An older app wrote all texts down with LF only. Then what is the same keeps its endings.
	if (!file.includes('\r')) return { changes };
	const places: number[] = [];
	let place = -1;
	for (const text of doc.iterLines()) places.push((place += text.length + 1));
	places.pop();
	const ends = Array.from(rest.ends ?? allUsual(places.length, rest.usual));
	return { changes, effects: setEnds.of({ places, ends }) };
}
