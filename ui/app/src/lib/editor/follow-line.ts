import type { Text } from '@codemirror/state';

const isBlank = (line: string | undefined) => line === undefined || /^[ \t]*$/.test(line);
/** What can have its end far below, and then all between is no text. */
const OPEN = /%%|\$\$|<|-->|```|~~~/;
/** Of a heading, a table or the properties. */
const UNDERLINE = /^[\s>|:]*[-=][\s|:=-]*$/;
/** Also in a quote or list, although those headings do not count. */
const HEADING = /^[^\p{L}]*#/u;
const ATX = /^ {0,3}#{1,6}([ \t]|$)/;
/** Behind an empty line this belongs to nothing above it. */
const START = /^(\p{L}|#{1,6}[ \t])/u;

/**
 * Where a line of the saved text is in the text that the editor has now, which can have changes that are not saved. The line is where
 * the place `name` of a link starts, a heading or `^block`. Null if the place could be on another line now, or be gone.
 *
 * What a place is, only the daemon knows. So this does not look for it: it follows the line only if the changes are such that they
 * cannot make another place of this name, nor change what the line is. `followed_lines.rs` compares it with the daemon's rules.
 */
export function followLine(saved: Text, now: Text, line: number, name: string): number | null {
	if (line < 1 || line > saved.lines) return null;
	if (saved.eq(now)) return line;
	const [old, current] = [saved.toJSON(), now.toJSON()];
	const most = Math.min(old.length, current.length);
	let above = 0;
	while (above < most && old[above] === current[above]) above += 1;
	let below = 0;
	while (below < most - above && old[old.length - 1 - below] === current[current.length - 1 - below]) below += 1;
	const [oldEnd, end] = [old.length - below, current.length - below];
	const isAbove = line <= above;
	if (!isAbove && line <= oldEnd) return null;

	const isBlock = name.startsWith('^');
	const changed = [...old.slice(above, oldEnd), ...current.slice(above, end)];
	// The first heading of a name is the one that counts, whatever is below it.
	if (isAbove && !isBlock) return isWhole(old.slice(line - 1, above)) && !endsProperties(old, line, changed) ? line : null;

	// What is changed can also belong to the lines above it, up to an empty one, and to those below it, down to one that starts anew.
	let top = above;
	while (top > 0 && !isBlank(old[top - 1])) top -= 1;
	const shift = end - oldEnd;
	const isStart = (at: number) => START.test(old[at]) && isBlank(current[at + shift - 1]) && (at === line - 1 || isBlank(old[at - 1]));
	let next = oldEnd;
	while (next < old.length && next !== line - 1 && !isStart(next)) next += 1;
	const near = [...old.slice(top, above), ...changed, ...old.slice(oldEnd, next)];
	if (isBlock) {
		// The last block with an id counts, and `^id` can be the id of what is above it. Where a formula ends cannot be seen here.
		if (near.some((it) => it.includes('^') || OPEN.test(it)) || old.slice(0, above).some((it) => it.includes('$$'))) return null;
		if (isAbove) return !endsProperties(old, line, changed) ? line : null;
	}
	const canMatter = (it: string) => OPEN.test(it) || UNDERLINE.test(it) || (!isBlock && HEADING.test(it));
	return isStart(next) && !near.some(canMatter) ? line + shift : null;
}

/** Whether these lines have all of the heading that starts with the first one: it can have its underline in what is changed. */
function isWhole(lines: string[]): boolean {
	if (ATX.test(lines[0])) return true;
	const end = lines.findIndex((it, at) => at > 0 && (isBlank(it) || UNDERLINE.test(it)));
	return end > 0 && !isBlank(lines[end]);
}

/** Whether the properties, which start in the first line, could end in what is changed. Then all above that is no text. */
function endsProperties(old: string[], line: number, changed: string[]): boolean {
	const isMark = (it: string) => /^\s*---/.test(it);
	return isMark(old[0]) && !old.slice(1, line - 1).some((it) => /^---[ \t]*$/.test(it)) && changed.some(isMark);
}

/** Where a text is, or only a line near it if it cannot be known which one it is now. */
export type TextPlace = { line: number; from: number | null };

/**
 * The same for a `text` in a line of the saved text, by its column there if that is known. `from` is only there if no other one can be meant: all up to
 * the end of it is as it was, or all from its start on, and none came or went.
 */
export function followText(saved: Text, now: Text, line: number, column: number | null, text: string): TextPlace | null {
	if (line < 1 || line > saved.lines) return null;
	const start = saved.line(line);
	const place = column === null ? null : start.from + column;
	if (place !== null && saved.sliceString(place, place + text.length) !== text) return null;
	if (saved.eq(now)) return { line, from: place };
	const [old, current] = [saved.toString(), now.toString()];
	const most = Math.min(old.length, current.length);
	let above = 0;
	while (above < most && old[above] === current[above]) above += 1;
	let below = 0;
	while (below < most && old[old.length - 1 - below] === current[current.length - 1 - below]) below += 1;
	// If they overlap, as in `a a` that is `a` now, what is in both can be the start or the end.
	const same = Math.min(above, most - below);
	const sameEnd = old.length - Math.min(below, most - above);
	const shift = current.length - old.length;
	const known = (from: number, to: number) => (to <= same ? 0 : from >= sameEnd ? shift : null);
	const moved = place === null ? null : known(place, place + text.length);
	if (place !== null && moved !== null && countOf(old, text) === countOf(current, text)) {
		const from = place + moved;
		return { line: now.lineAt(from).number, from };
	}
	const ofStart = known(start.from, start.from);
	if (ofStart !== null) return { line: now.lineAt(start.from + ofStart).number, from: null };
	const ofEnd = known(start.to, start.to);
	if (ofEnd !== null) return { line: now.lineAt(start.to + ofEnd).number, from: null };
	let nearest = 0;
	now.toJSON().forEach((it, at) => {
		if (it === start.text && Math.abs(at + 1 - line) < Math.abs(nearest - line)) nearest = at + 1;
	});
	return { line: nearest || Math.min(line, now.lines), from: null };
}

function countOf(text: string, part: string): number {
	let count = 0;
	for (let at = text.indexOf(part); at >= 0; at = text.indexOf(part, at + 1)) count += 1;
	return count;
}
