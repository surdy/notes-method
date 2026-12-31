/**
 * The editor has lines, and knows no line endings, and no byte order mark. Here is what the file has between and before them, so that a
 * note is saved as it was, except for what the user has changed.
 *
 * Each line keeps its own ending when text above it comes or goes, and gets it back with undo. A new line gets that of the line it is
 * in. A CR alone ends a line for the editor but not for the daemon and most programs, so it stays where it is and is never added.
 */
import { invertedEffects, isolateHistory } from '@codemirror/commands';
import {
	EditorState,
	StateEffect,
	StateField,
	Text,
	Transaction,
	type Extension,
	type TransactionSpec
} from '@codemirror/state';

const ENDINGS = ['\n', '\r\n', '\r'];
const [LF, CRLF, CR] = [0, 1, 2];

interface FileText {
	mark: string;
	/** What the note has in most lines: `LF` or `CRLF`. */
	usual: number;
	/** What is behind each line but the last one. */
	kinds: Uint8Array;
	isAllUsual: boolean;
	/** A number for each of these breaks. One that comes back with undo has the number that it had. */
	ids: Int32Array;
	/** The breaks that were taken away, by their places. */
	gone: GoneBreaks[];
	nextId: number;
	/** The last change is not in the history. */
	isByOthers: boolean;
}

/**
 * Breaks that all were at this place, in their order. They stay here for undo. The history does not tell an effect where its changes
 * are after a change that is not in the history, so the places are followed here.
 */
interface GoneBreaks {
	at: number;
	ids: number[];
	kinds: number[];
}

/** The lines of a file for the editor, and what else is in it. */
function read(file: string): { doc: Text; mark: string; usual: number; kinds: Uint8Array } {
	const mark = /^\uFEFF*/.exec(file)![0];
	const text = file.slice(mark.length);
	if (!text.includes('\r')) {
		const doc = Text.of(text.split('\n'));
		return { doc, mark, usual: LF, kinds: new Uint8Array(doc.lines - 1).fill(LF) };
	}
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
	return { doc: Text.of(lines), mark, usual: count[CRLF] > count[LF] ? CRLF : LF, kinds: Uint8Array.from(found) };
}

/** Another text of the file takes the place of all lines. */
const setFile = StateEffect.define<{ mark: string; kinds: Uint8Array }>();
const setMark = StateEffect.define<string>();
/** With an undo or a redo: which breaks come back, and which go that came since. */
const bringBack = StateEffect.define<{ ids: number[]; kinds: number[]; born: number[] }>();

/** The endings of the lines that a change puts in the place of `old`, whose own are `ends`. `near` is for those that are new. */
function endsOf(lines: Text, old: Text, ends: Uint8Array, near: number, isInput: boolean): Uint8Array {
	const [count, before] = [lines.lines - 1, ends.length];
	const result = new Uint8Array(count).fill(near);
	// What somebody types, pastes or drops are new lines, whatever they are put in the place of.
	if (count === 0 || before === 0 || isInput) return result;
	if (count === before) return ends;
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

interface Step {
	value: FileText;
	/** What undo needs. */
	back: StateEffect<unknown>[];
}

const steps = new WeakMap<Transaction, Step>();

/** What a transaction makes of the endings. Both the field and the history ask for it. */
function step(tr: Transaction): Step {
	let done = steps.get(tr);
	if (!done) {
		done = follow(tr.startState.field(field), tr);
		steps.set(tr, done);
	}
	return done;
}

function follow(value: FileText, tr: Transaction): Step {
	const back: StateEffect<unknown>[] = [];
	let kindsOfFile: Uint8Array | null = null;
	const kindsBack = new Map<number, number>();
	const born = new Set<number>();
	for (const effect of tr.effects) {
		if (effect.is(setFile)) kindsOfFile = effect.value.kinds;
		if (effect.is(setFile) || effect.is(setMark)) {
			back.push(setMark.of(value.mark));
			value = { ...value, mark: effect.is(setMark) ? effect.value : effect.value.mark };
		}
		if (effect.is(bringBack)) {
			effect.value.ids.forEach((id, index) => kindsBack.set(id, effect.value.kinds[index]));
			for (const id of effect.value.born) born.add(id);
		}
	}
	if (!tr.docChanged) return { value, back: back.slice(0, 1) };
	value = { ...value, isByOthers: tr.annotation(Transaction.addToHistory) === false };

	const before = tr.startState.doc;
	let [added, removed] = [0, 0];
	tr.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
		added += inserted.lines - 1;
		removed += before.lineAt(toA).number - before.lineAt(fromA).number;
	}, true);
	if (added === 0 && removed === 0) {
		const gone = value.gone.length === 0 ? value.gone : value.gone.map((some) => ({ ...some, at: tr.changes.mapPos(some.at, 1) }));
		return { value: { ...value, gone }, back: back.slice(0, 1) };
	}

	// The history gives back all that went, also at places that have become one. The order is the same as here.
	const returning = value.gone.flatMap(({ ids }) => ids.filter((id) => kindsBack.has(id) && !born.has(id)));
	const isBack = returning.length === added;
	const returned = new Set(isBack ? returning : []);
	const isInput = tr.isUserEvent('input');
	const kinds = new Uint8Array(tr.newDoc.lines - 1);
	const ids = new Int32Array(kinds.length);
	const gone: GoneBreaks[] = [];
	const inverse = { ids: [] as number[], kinds: [] as number[], born: [] as number[] };
	let { nextId } = value;
	let [from, to, next, returnedCount] = [0, 0, 0, 0];
	let shift = 0;
	const stay = (until: number) => {
		kinds.set(value.kinds.subarray(from, until), to);
		ids.set(value.ids.subarray(from, until), to);
		to += until - from;
		from = until;
	};
	// Those that come back can have been noted a bit beside the place where the history puts them.
	const stayGone = ({ at, ids, kinds }: GoneBreaks, moved: number) => {
		const isGone = (_: number, index: number) => !returned.has(ids[index]);
		if (ids.some(isGone)) gone.push({ at: at + moved, ids: ids.filter(isGone), kinds: kinds.filter(isGone) });
	};
	tr.changes.iterChanges((fromA, toA, fromB, toB, inserted) => {
		const first = before.lineAt(fromA).number;
		const last = toA === fromA ? first : before.lineAt(toA).number;
		stay(first - 1);

		// All that is gone from here now, in the order that it had.
		for (; next < value.gone.length && value.gone[next].at < fromA; next += 1) {
			stayGone(value.gone[next], fromB - fromA);
		}
		const [above, below]: GoneBreaks[] = [fromB, toB].map((at) => ({ at, ids: [], kinds: [] }));
		let isAbove = isBack;
		const take = (id: number, kind: number) => {
			if (returned.has(id)) {
				isAbove = false;
				return;
			}
			const side = isAbove ? above : below;
			side.ids.push(id);
			side.kinds.push(kind);
		};
		const takeUntil = (place: number) => {
			for (; next < value.gone.length && value.gone[next].at <= place; next += 1) {
				const some = value.gone[next];
				some.ids.forEach((id, index) => take(id, some.kinds[index]));
			}
		};
		for (let line = first; line < last; line += 1) {
			takeUntil(before.line(line).to);
			const [id, kind] = [value.ids[line - 1], value.kinds[line - 1]];
			take(id, kind);
			inverse.ids.push(id);
			inverse.kinds.push(kind);
		}
		takeUntil(toA);
		for (const some of [above, below]) if (some.ids.length > 0) gone.push(some);

		const old = value.kinds.subarray(first - 1, last - 1);
		const near = endNear(value.kinds, first, value.usual);
		const own = isBack ? null : endsOf(inserted, before.slice(fromA, toA), old, near, isInput);
		for (let index = 0; index < inserted.lines - 1; index += 1) {
			const id = isBack ? returning[returnedCount++] : nextId++;
			ids[to] = id;
			kinds[to] = own ? own[index] : kindsBack.get(id)!;
			inverse.born.push(id);
			to += 1;
		}
		from = last - 1;
		shift = toB - toA;
	}, true);
	stay(value.kinds.length);
	for (; next < value.gone.length; next += 1) stayGone(value.gone[next], shift);

	const all = kindsOfFile?.length === kinds.length ? kindsOfFile : kinds;
	return {
		value: { ...value, kinds: all, isAllUsual: all.every((kind) => kind === value.usual), ids, gone, nextId },
		back: [...back.slice(0, 1), bringBack.of(inverse)]
	};
}

const start = ({ mark, usual, kinds }: Pick<FileText, 'mark' | 'usual' | 'kinds'>): FileText => ({
	mark,
	usual,
	kinds,
	isAllUsual: kinds.every((kind) => kind === usual),
	ids: Int32Array.from(kinds.keys()),
	gone: [],
	nextId: kinds.length,
	isByOthers: false
});

const field = StateField.define<FileText>({
	create: () => start({ mark: '', usual: LF, kinds: new Uint8Array(0) }),
	update: (value, tr) => (tr.docChanged || tr.effects.length > 0 ? step(tr).value : value)
});

/**
 * Undo does not take back at once what somebody did before and after a change of others. There the history does not tell which of the
 * breaks was above the other.
 */
const undoApart = EditorState.transactionExtender.of((tr) =>
	tr.docChanged && tr.startState.field(field).isByOthers ? { annotations: isolateHistory.of('before') } : null
);

/** The text of a file for a new editor state. */
export function openFile(file: string): { doc: Text; extension: Extension } {
	const { doc, ...rest } = read(file);
	return { doc, extension: [field.init(() => start(rest)), invertedEffects.of((tr) => step(tr).back), undoApart] };
}

/** The file with what the editor has now. */
export function fileText(state: EditorState): string {
	const { mark, usual, kinds, isAllUsual } = state.field(field);
	const { doc } = state;
	if (isAllUsual) return mark + doc.sliceString(0, doc.length, ENDINGS[usual]);
	const parts = [mark];
	let line = 0;
	for (const text of doc.iterLines()) {
		parts.push(text, line < kinds.length ? ENDINGS[kinds[line]] : '');
		line += 1;
	}
	return parts.join('');
}

/**
 * Puts another text of the same file in the place of all that is there. If it `isExact`, it is what `fileText` gave. An older app wrote
 * all texts down with LF only and without the byte order mark. Of such a text, the lines that are the same keep their endings.
 */
export function replaceFile(state: EditorState, file: string, isExact: boolean): TransactionSpec {
	const { doc, mark, kinds } = read(file);
	const changes = { from: 0, to: state.doc.length, insert: doc };
	return isExact || file.includes('\r') ? { changes, effects: setFile.of({ mark, kinds }) } : { changes };
}
